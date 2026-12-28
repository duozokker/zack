#!/usr/bin/env python3
"""Real black-box client drivers (Claude Code, Codex, OpenCode) for Zack day tests.

All clients run against our localhost FakeModelServer with isolated homes and
configs — no login, no real LLM, no external network.
"""
from __future__ import annotations

import base64
import contextlib
import fcntl
import json
import os
import pty
import select
import shutil
import signal
import socket
import struct
import subprocess
import termios
import threading
import time
import urllib.error
import urllib.request
import uuid
from typing import Any

from fake_model import FakeModelServer
from harness import HarnessError, Machine


def _find_bin(machine: Machine, name: str) -> str:
    found = shutil.which(name, path=machine.env["PATH"])
    if not found:
        raise HarnessError(f"Client binary {name!r} not found in PATH={machine.env['PATH']}")
    return found


def make_ask_prompt(
    req_id: str,
    owner_id: str,
    mark: str,
    question: str,
    *,
    issue_id: str | None = None,
    deadline_sec: int | None = None,
    fallback: str | None = None,
) -> str:
    parts = [f"req={req_id}", f"to={owner_id}", f"mark={mark}"]
    if issue_id:
        parts.append(f"issue={issue_id}")
    if deadline_sec is not None:
        parts.append(f"deadline_sec={deadline_sec}")
    if fallback:
        parts.append(f"fallback={fallback}")
    parts.append(f"q={question}")
    return "[" + "DAY_ASK " + " ".join(parts) + "]"


def make_read_prompt(req_id: str) -> str:
    return f"[DAY_READ req={req_id}]"


def make_busy_prompt(gate_id: str) -> str:
    return f"[DAY_BUSY gate={gate_id}]"


def make_ping_prompt(mark: str) -> str:
    return f"[DAY_PING mark={mark}]"


def run_claude_once(
    machine: Machine,
    prompt: str,
    session_id: str | None = None,
    timeout: float = 45.0,
) -> tuple[str, int, str]:
    """Run one non-interactive Claude Code session (`claude -p`) and wait for exit."""
    sid = session_id or str(uuid.uuid4())
    claude_bin = _find_bin(machine, "claude")
    cmd = [
        claude_bin,
        "-p",
        prompt,
        "--session-id",
        sid,
        "--model",
        "sonnet",
        "--permission-mode",
        "bypassPermissions",
    ]
    done = subprocess.run(
        cmd,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
        env=machine.env,
        cwd=machine.work_dir,
        timeout=timeout,
    )
    out = (done.stdout or "") + "\n" + (done.stderr or "")
    return sid, done.returncode, out.strip()


class ClaudeInteractiveSession:
    """Real interactive Claude Code TUI running inside a PTY (Stories B, C, D)."""

    def __init__(self, machine: Machine, model: FakeModelServer) -> None:
        self.machine = machine
        self.model = model
        self.pid: int | None = None
        self.fd: int | None = None
        self._buf = bytearray()
        self._stop = threading.Event()
        self._pump_thread: threading.Thread | None = None

    def _has_child(self, arg_word: str) -> bool:
        if self.pid is None:
            return False
        below = {self.pid}
        for _ in range(4):
            for entry in os.listdir("/proc"):
                if not entry.isdigit():
                    continue
                try:
                    stat = open(f"/proc/{entry}/stat", "r", encoding="utf-8", errors="ignore").read()
                    ppid = int(stat.rsplit(")", 1)[1].split()[1])
                    if ppid in below:
                        pid = int(entry)
                        below.add(pid)
                        raw = open(f"/proc/{entry}/cmdline", "rb").read()
                        if arg_word.encode() in raw.split(b"\0"):
                            return True
                except (OSError, ValueError, IndexError):
                    continue
        return False

    def start(self) -> None:
        claude_bin = _find_bin(self.machine, "claude")
        argv = [claude_bin, "--model", "sonnet", "--permission-mode", "bypassPermissions"]
        pid, fd = pty.fork()
        if pid == 0:
            os.chdir(str(self.machine.work_dir))
            os.execve(claude_bin, argv, self.machine.env)
        self.pid = pid
        self.fd = fd
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 40, 140, 0, 0))
        self._pump_thread = threading.Thread(target=self._pump_loop, daemon=True)
        self._pump_thread.start()
        # Wait until Claude TUI has spawned its `zack mcp` child (immune to slow/loaded startup).
        deadline = time.monotonic() + 20.0
        while time.monotonic() < deadline:
            if self._has_child("mcp"):
                break
            time.sleep(0.15)
        time.sleep(2.0)

    def _pump_loop(self) -> None:
        assert self.fd is not None
        while not self._stop.is_set():
            try:
                r, _, _ = select.select([self.fd], [], [], 0.1)
            except (OSError, ValueError):
                break
            if not r:
                continue
            try:
                chunk = os.read(self.fd, 65536)
            except OSError:
                break
            if not chunk:
                break
            self._buf.extend(chunk)
            # Answer terminal cursor-position and DA queries so the TUI never stalls.
            if b"\x1b[6n" in chunk:
                with contextlib.suppress(OSError):
                    os.write(self.fd, b"\x1b[1;1R")
            if b"\x1b[c" in chunk:
                with contextlib.suppress(OSError):
                    os.write(self.fd, b"\x1b[?1;2c")

    def send_line(self, text: str) -> None:
        assert self.fd is not None
        # Paste text then press Enter (CR). Small pause helps Ink/TUI commit input.
        os.write(self.fd, text.encode("utf-8"))
        time.sleep(0.4)
        os.write(self.fd, b"\r")

    def send_clear(self) -> None:
        assert self.fd is not None
        os.write(self.fd, b"/clear")
        time.sleep(0.25)
        os.write(self.fd, b"\r")
        time.sleep(0.35)
        # In case slash autocomplete menu needs a second Enter:
        os.write(self.fd, b"\r")
        time.sleep(1.5)

    def alive(self) -> bool:
        if self.pid is None:
            return False
        try:
            pid, _ = os.waitpid(self.pid, os.WNOHANG)
            return pid == 0
        except ChildProcessError:
            return False

    def tail_text(self, chars: int = 800) -> str:
        return self._buf[-chars:].decode("utf-8", "replace")

    def close(self) -> None:
        self._stop.set()
        if self.pid is not None:
            with contextlib.suppress(ProcessLookupError):
                os.kill(self.pid, signal.SIGHUP)
            deadline = time.monotonic() + 3.0
            while time.monotonic() < deadline:
                try:
                    pid, _ = os.waitpid(self.pid, os.WNOHANG)
                    if pid != 0:
                        break
                except ChildProcessError:
                    break
                time.sleep(0.1)
            with contextlib.suppress(ProcessLookupError):
                os.kill(self.pid, signal.SIGKILL)
            with contextlib.suppress(ChildProcessError):
                os.waitpid(self.pid, 0)
            self.pid = None
        if self.fd is not None:
            with contextlib.suppress(OSError):
                os.close(self.fd)
            self.fd = None


def ask_in_claude_session(
    sess: ClaudeInteractiveSession,
    model: FakeModelServer,
    prompt: str,
    req_id: str,
    timeout: float = 30.0,
) -> str | None:
    """Send one ask prompt into an already-running Claude PTY and wait until ask_done."""
    before = model.snapshot_index()
    sess.send_line(prompt)
    turns = model.wait_for(
        lambda ts: any(t.kind == "ask_done" and req_id in t.ask_reqs_in_history for t in ts),
        since_index=before,
        timeout=min(8.0, timeout),
    )
    if not any(t.kind == "ask_done" and req_id in t.ask_reqs_in_history for t in turns):
        # If the TUI buffered the paste before committing, press Enter once more.
        if not any(t.kind == "ask_start" and req_id in t.ask_reqs_in_history for t in turns):
            with contextlib.suppress(OSError):
                if sess.fd is not None:
                    os.write(sess.fd, b"\r")
        turns = model.wait_for(
            lambda ts: any(t.kind == "ask_done" and req_id in t.ask_reqs_in_history for t in ts),
            since_index=before,
            timeout=max(5.0, timeout - 8.0),
        )
    if not any(t.kind == "ask_done" and req_id in t.ask_reqs_in_history for t in turns):
        raise HarnessError(
            f"Interactive Claude session did not finish ask {req_id} within {timeout:.1f}s:\n{sess.tail_text()}"
        )
    return next((t.session_header for t in turns if t.session_header), None)


def read_in_claude_session(
    sess: ClaudeInteractiveSession,
    model: FakeModelServer,
    req_id: str,
    timeout: float = 20.0,
) -> list[Any]:
    """Ask an open Claude PTY to read `req_id` via `request.list` and wait until read_done."""
    before = model.snapshot_index()
    sess.send_line(make_read_prompt(req_id))
    turns = model.wait_for(
        lambda ts: any(t.kind == "read_done" for t in ts),
        since_index=before,
        timeout=min(8.0, timeout),
    )
    if not any(t.kind == "read_done" for t in turns):
        if not any(t.kind == "read_start" for t in turns):
            with contextlib.suppress(OSError):
                if sess.fd is not None:
                    os.write(sess.fd, b"\r")
        turns = model.wait_for(
            lambda ts: any(t.kind == "read_done" for t in ts),
            since_index=before,
            timeout=max(5.0, timeout - 8.0),
        )
    if not any(t.kind == "read_done" for t in turns):
        raise HarnessError(
            f"Interactive Claude session did not finish read {req_id} within {timeout:.1f}s:\n{sess.tail_text()}"
        )
    return turns


def run_claude_terminal_and_close(
    machine: Machine,
    model: FakeModelServer,
    prompt: str,
    req_id: str,
    timeout: float = 30.0,
) -> str | None:
    """Start a real interactive Claude Code terminal session, ask one question, then close the window."""
    sess = ClaudeInteractiveSession(machine, model)
    sess.start()
    try:
        ask_sid = ask_in_claude_session(sess, model, prompt, req_id, timeout=timeout)
        # Brief pause so transcript and MCP ask metadata flush cleanly before window closes.
        time.sleep(1.0)
        return ask_sid
    finally:
        sess.close()
        time.sleep(0.8)


def run_codex_once(
    machine: Machine,
    prompt: str,
    timeout: float = 45.0,
) -> tuple[str | None, int, str]:
    """Run one non-interactive Codex session (`codex exec`) and wait for exit."""
    codex_bin = _find_bin(machine, "codex")
    cmd = [
        codex_bin,
        "exec",
        "--skip-git-repo-check",
        "--dangerously-bypass-approvals-and-sandbox",
        "--trust",
        prompt,
    ]
    done = subprocess.run(
        cmd,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
        env=machine.env,
        cwd=machine.work_dir,
        timeout=timeout,
    )
    out = (done.stdout or "") + "\n" + (done.stderr or "")
    # Codex prints session id as UUIDv7 in stderr/stdout header.
    import re
    m = re.search(r"session id:\s*([0-9a-f-]{36})", out, re.I) or re.search(
        r"([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})", out
    )
    return (m.group(1) if m else None), done.returncode, out.strip()


class OpenCodeServer:
    """Real `opencode serve` instance for OpenCode black-box tests (Stories A, B)."""

    def __init__(self, machine: Machine) -> None:
        self.machine = machine
        self.port: int = 0
        self.proc: subprocess.Popen[bytes] | None = None
        self.log_path = machine.root / "opencode.log"
        pwd = machine.env.get("OPENCODE_PASSWORD", "daytest-local")
        self._auth = "Basic " + base64.b64encode(f"opencode:{pwd}".encode()).decode()

    def start(self) -> None:
        oc_bin = _find_bin(self.machine, "opencode")
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            self.port = s.getsockname()[1]
        log_fh = open(self.log_path, "ab")
        self.proc = subprocess.Popen(
            [oc_bin, "serve", "--hostname", "127.0.0.1", "--port", str(self.port)],
            stdin=subprocess.DEVNULL,
            stdout=log_fh,
            stderr=log_fh,
            env=self.machine.env,
            cwd=self.machine.work_dir,
            start_new_session=True,
        )
        log_fh.close()
        deadline = time.monotonic() + 20.0
        while time.monotonic() < deadline:
            try:
                st, _ = self.call("GET", "/api/session")
                if st == 200:
                    return
            except Exception:
                pass
            if self.proc.poll() is not None:
                break
            time.sleep(0.1)
        tail = self.log_path.read_text("utf-8", "replace")[-1500:]
        raise HarnessError(f"opencode serve failed to boot:\n{tail}")

    def call(self, method: str, path: str, body: dict[str, Any] | None = None) -> tuple[int, Any]:
        req = urllib.request.Request(
            f"http://127.0.0.1:{self.port}{path}",
            method=method,
            data=(json.dumps(body).encode("utf-8") if body is not None else None),
            headers={"authorization": self._auth, "content-type": "application/json"},
        )
        try:
            with urllib.request.urlopen(req, timeout=15) as resp:
                raw = resp.read().decode("utf-8", "replace")
                return resp.status, (json.loads(raw) if raw[:1] in "{[" else raw)
        except urllib.error.HTTPError as e:
            raw = e.read().decode("utf-8", "replace")
            return e.code, raw

    def create_session(self) -> str:
        st, data = self.call("POST", "/api/session", {"location": {"directory": str(self.machine.work_dir)}})
        if st not in (200, 201) or not isinstance(data, dict) or "data" not in data:
            raise HarnessError(f"opencode create_session failed: HTTP {st} {data}")
        return str(data["data"]["id"])

    def prompt(self, session_id: str, text: str) -> None:
        st, data = self.call("POST", f"/api/session/{session_id}/prompt", {"text": text})
        if st not in (200, 201, 202):
            raise HarnessError(f"opencode prompt failed: HTTP {st} {data}")

    def stop(self) -> None:
        if self.proc is None:
            return
        with contextlib.suppress(ProcessLookupError):
            self.proc.terminate()
        try:
            self.proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            with contextlib.suppress(ProcessLookupError):
                self.proc.kill()
            self.proc.wait(timeout=5)
        self.proc = None
