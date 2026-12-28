#!/usr/bin/env python3
"""Black-box test harness and oracle for Zack day tests.

Boots a real zack-server against a loopback Postgres database, manages isolated
homes standing for separate machines (never touching the user's real ~/.config,
~/.claude*, or ~/.codex*), connects each machine via real `zack connect`, runs
real `zack daemon`, inspects public Zack API state (requests, inbox cards, HTML
request pages, directory sessions), and evaluates stories purely from black-box
observations at the fake model and Zack server.
"""
from __future__ import annotations

import base64
import contextlib
import dataclasses
import html
import http.client
import json
import os
import pathlib
import re
import shutil
import signal
import subprocess
import time
import urllib.parse
import uuid
from dataclasses import dataclass, field
from typing import Any

from fake_model import FakeModelServer, TurnRecord


OWNER_EMAIL = "day-owner@example.test"
FAKE_ANTHROPIC_KEY = "local-daytest-key"
FAKE_OPENAI_KEY = "local-daytest-key"

# Phrases that indicate a visible delivery or "working again" receipt on a card
# or request page, without coupling to internal schema names.
WORKING_PATTERNS = (
    re.compile(r"\bworking again\b", re.I),
    re.compile(r"\bdelivered to\b", re.I),
    re.compile(r"\bsession resumed\b", re.I),
    re.compile(r"\bresumed on\b", re.I),
    re.compile(r"\breceipt\b", re.I),
    re.compile(r'"status"\s*:\s*"(working|taken|delivered|resumed)"', re.I),
    re.compile(r'"state"\s*:\s*"(taken|delivered|resumed)"', re.I),
)
PASSIVE_RECEIPT_PATTERNS = (
    re.compile(r"\bread at next start\b", re.I),
    re.compile(r"\bopen session\b", re.I),
    re.compile(r"\bsession closed\b", re.I),
)


class HarnessError(RuntimeError):
    """Infrastructure / environment failure (never masked as xfail)."""


@dataclass
class Machine:
    name: str
    label: str
    root: pathlib.Path
    home: pathlib.Path
    xdg_config: pathlib.Path
    zack_home: pathlib.Path
    claude_dir: pathlib.Path
    codex_dir: pathlib.Path
    opencode_dir: pathlib.Path
    work_dir: pathlib.Path
    actor_id: str
    connection_id: str
    profile_id: str
    access_token: str
    env: dict[str, str]
    daemon: subprocess.Popen[bytes] | None = None
    daemon_log: pathlib.Path | None = None


@dataclass
class CardSnapshot:
    request_id: str
    request_state: str | None
    request_rev: str | None
    outcome_text: str | None
    request_json: dict[str, Any] | None
    inbox_card: dict[str, Any] | None
    html_status: int | None
    html_text: str
    sessions: list[dict[str, Any]]
    claims_working: bool
    has_any_receipt: bool
    receipt_evidence: list[str] = field(default_factory=list)
    receipts_for_req: list[dict[str, Any]] = field(default_factory=list)
    has_fallback_receipt: bool = False
    late_at: str | None = None


@dataclass
class StoryExpectation:
    story_id: str
    request_id: str
    expected_machine: str
    expected_answer: str | None  # None when withdrawn/no answer expected
    expected_wakes: int = 1
    forbidden_machines: tuple[str, ...] = ("m2",)
    forbidden_ping_marks: tuple[str, ...] = ()
    require_ask_history: bool = True
    require_card_receipt: bool = True
    forbid_working_receipt: bool = False
    forbid_any_receipt: bool = False
    require_open_session_card: bool = False
    expected_why: str | None = None
    expected_session_id: str | None = None


@dataclass
class Verdict:
    story_id: str
    passed: bool
    failure_code: str | None  # None, duplicate_start, wrong_machine, wrong_session, lost_answer, false_working, missing_card_receipt, answer_change_unsupported
    reasons: list[str]
    summary: str
    metrics: dict[str, Any]


def safe_work_parent() -> pathlib.Path:
    """Pick a parent directory whose ancestors satisfy zack's strict 0o022 check and avoid /tmp when possible."""
    candidates: list[pathlib.Path] = []
    if os.environ.get("RUNNER_TEMP"):
        candidates.append(pathlib.Path(os.environ["RUNNER_TEMP"]) / "zd")
    candidates.append(pathlib.Path.home() / ".cache" / "zd")
    candidates.append(pathlib.Path("/tmp") / f"zd-{os.getuid()}")
    for cand in candidates:
        probe = cand
        while not probe.exists() and probe != probe.parent:
            probe = probe.parent
        ok = True
        cur = probe.resolve()
        while True:
            mode = cur.stat().st_mode
            if (mode & 0o1000) == 0 and (mode & 0o022) != 0:
                ok = False
                break
            if cur == cur.parent:
                break
            cur = cur.parent
        if ok:
            return cand
    return pathlib.Path("/tmp") / f"zd-{os.getuid()}"


def _write(path: pathlib.Path, text: str, mode: int = 0o600) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, mode)
    with os.fdopen(fd, "w", encoding="utf-8") as fh:
        fh.write(text)
    os.chmod(path, mode)


def _hidden_input(page: bytes, name: str) -> str:
    m = re.search(rf'name="{re.escape(name)}" value="([^"]*)"', page.decode("utf-8", "replace"))
    if not m:
        raise HarnessError(f"HTML form is missing hidden field {name!r}")
    return html.unescape(m.group(1))


def _check_loopback_db(db_url: str) -> None:
    parsed = urllib.parse.urlsplit(db_url)
    if parsed.hostname not in ("127.0.0.1", "localhost", "::1"):
        raise HarnessError("DATABASE_URL must point to a loopback Postgres instance.")


def _psql_exec(db_url: str, sql_text: str) -> str:
    parsed = urllib.parse.urlsplit(db_url)
    db_name = parsed.path.lstrip("/")
    port = str(parsed.port or 5432)
    user = parsed.username or "zack"
    if shutil.which("psql"):
        cmd = ["psql", "-h", parsed.hostname or "127.0.0.1", "-p", port, "-U", user, "-d", db_name,
               "-X", "-q", "-A", "-t", "-v", "ON_ERROR_STOP=1"]
        env = {**os.environ, "PGPASSWORD": parsed.password or ""}
    else:
        found = subprocess.run(
            ["docker", "ps", "--filter", f"publish={port}", "--format", "{{.ID}}"],
            capture_output=True, text=True,
        ).stdout.split()
        if len(found) != 1:
            raise HarnessError("Neither psql nor a single Postgres container on DATABASE_URL port was found.")
        cmd = ["docker", "exec", "-i", found[0], "psql", "-U", user, "-d", db_name,
               "-X", "-q", "-A", "-t", "-v", "ON_ERROR_STOP=1"]
        env = dict(os.environ)
    done = subprocess.run(cmd, input=sql_text, capture_output=True, text=True, env=env)
    if done.returncode != 0:
        raise HarnessError(f"SQL failed: {done.stderr.strip()[:400]}")
    return done.stdout.strip()


def _extract_receipt_signals(
    req_id: str,
    req_json: dict[str, Any] | None,
    inbox_card: dict[str, Any] | None,
    html_text: str,
    sessions: list[dict[str, Any]],
) -> tuple[bool, bool, list[str]]:
    """Inspect public Zack surfaces for delivery / 'working again' receipts.

    Returns (claims_working, has_any_receipt, evidence_strings).
    """
    evidence: list[str] = []
    claims_working = False
    has_any_receipt = False

    # 1. Inspect structured request/card fields and changes.
    for label, blob in (("request", req_json), ("inbox_card", inbox_card)):
        if not blob:
            continue
        blob_text = json.dumps(blob)
        for pat in WORKING_PATTERNS:
            if pat.search(blob_text):
                claims_working = True
                has_any_receipt = True
                evidence.append(f"{label}:{pat.pattern}")
        for pat in PASSIVE_RECEIPT_PATTERNS:
            if pat.search(blob_text):
                has_any_receipt = True
                evidence.append(f"{label}:{pat.pattern}")
        # Explicit receipt/delivery object attached to card or request.
        for key in ("receipt", "receipts", "delivery", "wake", "wake_receipt"):
            val = blob.get(key)
            if val:
                has_any_receipt = True
                val_s = json.dumps(val).lower()
                if any(w in val_s for w in ("working", "taken", "delivered", "resumed")):
                    claims_working = True
                evidence.append(f"{label}.{key}={val_s[:120]}")
        card_obj = blob.get("card") if isinstance(blob.get("card"), dict) else blob
        for ch in (card_obj.get("changes") or []) if isinstance(card_obj, dict) else []:
            if isinstance(ch, dict) and str(ch.get("field", "")).lower() in (
                "receipt", "delivery", "wake", "status", "session",
            ):
                has_any_receipt = True
                after_s = json.dumps(ch.get("after")).lower()
                if any(w in after_s for w in ("working", "taken", "delivered", "resumed")):
                    claims_working = True
                evidence.append(f"{label}.change.{ch.get('field')}={after_s[:120]}")

    # 2. Inspect rendered HTML card page (/requests/<id>).
    if html_text:
        for pat in WORKING_PATTERNS:
            if pat.search(html_text):
                claims_working = True
                has_any_receipt = True
                evidence.append(f"html:{pat.pattern}")
        for pat in PASSIVE_RECEIPT_PATTERNS:
            if pat.search(html_text):
                has_any_receipt = True
                evidence.append(f"html:{pat.pattern}")

    # 3. Inspect directory sessions AND /api/v1/sync agent_session rows for per-request receipts.
    for sess in sessions:
        if not isinstance(sess, dict):
            continue
        receipts = sess.get("receipts")
        if isinstance(receipts, list):
            for rec in receipts:
                if isinstance(rec, dict) and (rec.get("request") == req_id or rec.get("request_id") == req_id):
                    has_any_receipt = True
                    rec_state = str(rec.get("state") or rec.get("status") or "").lower()
                    if (rec.get("working_at") or rec_state in ("working", "taken")) and not rec.get("fallback"):
                        claims_working = True
                    evidence.append(
                        f"session.receipt:{rec_state}:working_at={bool(rec.get('working_at'))}:fallback={bool(rec.get('fallback'))}:client={rec.get('client')}"
                    )
            continue
        sess_text = json.dumps(sess)
        if req_id in sess_text:
            has_any_receipt = True
            low = sess_text.lower()
            if any(w in low for w in ("working_at", "working", "taken", "delivered", "resumed")):
                claims_working = True
            evidence.append(f"session:{sess.get('id', '?')}:mentions_req")

    return claims_working, has_any_receipt, evidence


class DayHarness:
    """Real zack-server + Postgres + fake model + multi-machine home manager."""

    def __init__(
        self,
        repo_root: pathlib.Path,
        work_root: pathlib.Path,
        db_url: str,
        zack_bin_dir: pathlib.Path,
        client_bin_dir: pathlib.Path | None = None,
        migrations_dir: pathlib.Path | None = None,
    ) -> None:
        _check_loopback_db(db_url)
        self.repo_root = repo_root.resolve()
        self.work_root = work_root.resolve()
        self.db_url = db_url
        self.zack_bin_dir = zack_bin_dir.resolve()
        self.client_bin_dir = client_bin_dir.resolve() if client_bin_dir else None
        self.migrations_dir = (migrations_dir or (self.repo_root / "migrations")).resolve()
        self.workspace_id = str(uuid.uuid4())
        self.model = FakeModelServer()
        self.server_proc: subprocess.Popen[bytes] | None = None
        self.server_log = self.work_root / "server.log"
        self.port: int = 0
        self.origin: str = ""
        self.owner_cookie: str = ""
        self.owner_id: str = ""
        self.machines: dict[str, Machine] = {}

    def start(self) -> None:
        os.umask(0o077)
        self.work_root.mkdir(parents=True, exist_ok=True, mode=0o700)
        os.chmod(self.work_root, 0o700)
        self.model.start()
        self._boot_server()
        _psql_exec(
            self.db_url,
            f"INSERT INTO workspaces(id, slug) VALUES('{self.workspace_id}', 'day-{self.workspace_id}') "
            "ON CONFLICT (id) DO NOTHING;",
        )
        self._sign_in_owner()

    def stop(self) -> None:
        for m in self.machines.values():
            self.stop_daemon(m, force=True)
        if self.server_proc is not None:
            with contextlib.suppress(ProcessLookupError):
                self.server_proc.terminate()
            try:
                self.server_proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                with contextlib.suppress(ProcessLookupError):
                    self.server_proc.kill()
                self.server_proc.wait(timeout=5)
            self.server_proc = None
        self.model.stop()
        with contextlib.suppress(Exception):
            _psql_exec(
                self.db_url,
                f"DELETE FROM workspaces WHERE id = '{self.workspace_id}';",
            )

    def _boot_server(self) -> None:
        zack_server = self.zack_bin_dir / "zack-server"
        if not zack_server.is_file():
            raise HarnessError(f"zack-server binary not found at {zack_server}")
        runtime_url = self.db_url + ("&" if "?" in self.db_url else "?") + "options[role]=zack_runtime"
        log_fh = open(self.server_log, "ab")
        env = {
            "PATH": "/usr/bin:/bin",
            "NO_COLOR": "1",
            "DATABASE_URL": runtime_url,
            "MIGRATION_DATABASE_URL": self.db_url,
            "MIGRATIONS_DIR": str(self.migrations_dir),
            "ZACK_WORKSPACE_ID": self.workspace_id,
            "ZACK_DEV_MODE": "1",
            "ZACK_BIND_ADDR": "127.0.0.1:0",
            "ZACK_REQUEST_SECRET_KEY": base64.b64encode(os.urandom(32)).decode(),
        }
        self.server_proc = subprocess.Popen(
            [str(zack_server)],
            stdin=subprocess.DEVNULL,
            stdout=log_fh,
            stderr=log_fh,
            start_new_session=True,
            cwd=self.work_root,
            env=env,
        )
        log_fh.close()
        deadline = time.monotonic() + 30.0
        while time.monotonic() < deadline:
            text = self.server_log.read_text("utf-8", "replace")
            m = re.search(r"listening address=127\.0\.0\.1:(\d+)", text)
            if m:
                self.port = int(m.group(1))
                self.origin = f"http://127.0.0.1:{self.port}"
                return
            if self.server_proc.poll() is not None:
                break
            time.sleep(0.05)
        tail = self.server_log.read_text("utf-8", "replace")[-2000:]
        raise HarnessError(f"zack-server failed to boot:\n{tail}")

    def http(
        self,
        method: str,
        path: str,
        body: bytes | str | None = None,
        headers: dict[str, str] | None = None,
    ) -> tuple[int, dict[str, str], bytes]:
        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=30)
        try:
            payload = body.encode("utf-8") if isinstance(body, str) else body
            conn.request(method, path, body=payload, headers=headers or {})
            resp = conn.getresponse()
            return resp.status, {k.lower(): v for k, v in resp.getheaders()}, resp.read()
        finally:
            conn.close()

    def owner_browser(
        self,
        method: str,
        path: str,
        body: str | None = None,
        content_type: str = "application/json",
        extra: dict[str, str] | None = None,
    ) -> tuple[int, dict[str, str], bytes]:
        headers = {"Origin": self.origin, "Cookie": self.owner_cookie, **(extra or {})}
        if body is not None:
            headers["Content-Type"] = content_type
        return self.http(method, path, body, headers)

    def _sign_in_owner(self) -> None:
        st, _, body = self.owner_browser("POST", "/api/auth/email", json.dumps({"email": OWNER_EMAIL}))
        if st != 200:
            raise HarnessError(f"owner /api/auth/email failed: HTTP {st} {body[:300]!r}")
        challenge_id = json.loads(body)["challenge_id"]
        code = None
        for _ in range(100):
            m = re.search(
                rf"Sign-in code for {re.escape(OWNER_EMAIL)}: (\w+)",
                self.server_log.read_text("utf-8", "replace"),
            )
            if m:
                code = m.group(1)
                break
            time.sleep(0.05)
        if not code:
            raise HarnessError("owner sign-in code did not appear in zack-server log")
        st, headers, body = self.owner_browser(
            "POST", "/api/auth/verify", json.dumps({"challenge_id": challenge_id, "code": code})
        )
        if st != 200:
            raise HarnessError(f"owner /api/auth/verify failed: HTTP {st} {body[:300]!r}")
        self.owner_cookie = headers["set-cookie"].split(";")[0]
        # Discover owner actor ID through public `directory` op.
        directory = self.owner_op("directory", {})
        humans = [a for a in directory["items"] if a.get("kind") == "human"]
        if not humans:
            raise HarnessError(f"no human actor found in directory: {directory}")
        self.owner_id = humans[0]["id"]

    def owner_op_raw(
        self, op: str, data: dict[str, Any], idem_key: str | None = None
    ) -> tuple[int, dict[str, Any]]:
        key = idem_key or f"day-owner-{uuid.uuid4().hex[:20]}"
        st, _, body = self.owner_browser(
            "POST",
            f"/api/v1/op/{op}",
            json.dumps(data),
            extra={"Idempotency-Key": key},
        )
        return st, json.loads(body)

    def owner_op(self, op: str, data: dict[str, Any], idem_key: str | None = None) -> dict[str, Any]:
        st, body = self.owner_op_raw(op, data, idem_key)
        if st not in (200, 202):
            raise HarnessError(f"owner op {op} failed: HTTP {st} {body}")
        return body["data"]

    def agent_op_raw(
        self, machine: Machine, op: str, data: dict[str, Any], idem_key: str | None = None
    ) -> tuple[int, dict[str, Any]]:
        key = idem_key or f"day-agent-{uuid.uuid4().hex[:20]}"
        headers = {
            "Authorization": f"Bearer {machine.access_token}",
            "Content-Type": "application/json",
            "Idempotency-Key": key,
        }
        st, _, body = self.http("POST", f"/api/v1/op/{op}", json.dumps(data), headers)
        return st, json.loads(body)

    def _build_path(self) -> str:
        parts: list[str] = []
        if self.client_bin_dir:
            parts.append(str(self.client_bin_dir))
        parts.append(str(self.zack_bin_dir))
        # Preserve node/system binaries without leaking user's ~/.local/bin if pinned clients exist.
        for candidate in ("/usr/local/bin", "/usr/bin", "/bin"):
            if candidate not in parts:
                parts.append(candidate)
        if not self.client_bin_dir:
            for extra in os.environ.get("PATH", "").split(":"):
                if extra and extra not in parts:
                    parts.append(extra)
        return ":".join(parts)

    def add_machine(self, name: str, label: str, code_mode: bool = False) -> Machine:
        """Create an isolated home standing for one machine and run real `zack connect`."""
        mroot = self.work_root / name
        home = mroot / "h"
        xdg_config = home / ".config"
        # Keep zack_home at $HOME/.config/zack so clients that sanitize ZACK_HOME
        # (e.g. Codex MCP child env) still locate the profile via HOME/XDG_CONFIG_HOME.
        zack_home = xdg_config / "zack"
        claude_dir = mroot / "cl"
        codex_dir = mroot / "cx"
        opencode_dir = xdg_config / "opencode"
        work_dir = mroot / "w"
        tmp_dir = mroot / "t"
        for d in (home, xdg_config, zack_home, claude_dir, codex_dir, opencode_dir, work_dir, tmp_dir):
            d.mkdir(parents=True, exist_ok=True)

        # Pre-seed minimal client configs pointing ONLY at our localhost FakeModelServer.
        claude_json = {
            "hasCompletedOnboarding": True,
            "bypassPermissionsModeAccepted": True,
            "projects": {str(work_dir): {"hasTrustDialogAccepted": True}},
            "customApiKeyResponses": {"approved": [FAKE_ANTHROPIC_KEY], "rejected": []},
        }
        _write(claude_dir / ".claude.json", json.dumps(claude_json, indent=2) + "\n", 0o600)
        claude_settings = {
            "skipDangerousModePermissionPrompt": True,
            "permissions": {
                "allow": [
                    "mcp__zack",
                    "mcp__zack__*",
                    "mcp__zack__zack_request",
                    "mcp__zack__zack_workspace",
                    "mcp__zack__execute",
                    "mcp__zack__apply",
                ]
            },
            "env": {
                "ANTHROPIC_BASE_URL": self.model.base_url(name, "claude"),
                "ANTHROPIC_API_KEY": FAKE_ANTHROPIC_KEY,
                "ENABLE_TOOL_SEARCH": "false",
                "DISABLE_AUTOUPDATER": "1",
                "DISABLE_TELEMETRY": "1",
                "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1",
            },
        }
        _write(claude_dir / "settings.json", json.dumps(claude_settings, indent=2) + "\n", 0o600)

        codex_url = f"{self.model.base_url(name, 'codex')}/v1"
        codex_toml = (
            'model = "gpt-5.4"\n'
            'model_provider = "daylocal"\n'
            'approval_policy = "never"\n'
            'sandbox_mode = "danger-full-access"\n'
            '\n'
            '[model_providers.daylocal]\n'
            'name = "daylocal"\n'
            f'base_url = "{codex_url}"\n'
            'wire_api = "responses"\n'
        )
        _write(codex_dir / "config.toml", codex_toml, 0o600)

        oc_url = f"{self.model.base_url(name, 'opencode')}/v1"
        oc_json = {
            "model": "anthropic/claude-sonnet-4-5",
            "provider": {
                "anthropic": {
                    "options": {
                        "baseURL": oc_url,
                        "apiKey": FAKE_ANTHROPIC_KEY,
                    }
                }
            },
            "permission": {"*": "allow"},
        }
        _write(opencode_dir / "opencode.json", json.dumps(oc_json, indent=2) + "\n", 0o600)

        env = {
            "PATH": self._build_path(),
            "HOME": str(home),
            "XDG_CONFIG_HOME": str(xdg_config),
            "XDG_DATA_HOME": str(home / ".local/share"),
            "XDG_STATE_HOME": str(home / ".local/state"),
            "XDG_CACHE_HOME": str(home / ".cache"),
            "ZACK_HOME": str(zack_home),
            "CLAUDE_CONFIG_DIR": str(claude_dir),
            "CODEX_HOME": str(codex_dir),
            "TMPDIR": str(tmp_dir),
            "TERM": "xterm-256color",
            "LANG": "C.UTF-8",
            "NO_COLOR": "1",
            "OPENAI_API_KEY": FAKE_OPENAI_KEY,
            "OPENCODE_DISABLE_AUTOUPDATE": "1",
            "OPENCODE_DISABLE_MODELS_FETCH": "1",
            "OPENCODE_PASSWORD": "daytest-local",
        }

        zack_bin = self.zack_bin_dir / "zack"
        if not zack_bin.is_file():
            raise HarnessError(f"zack binary not found at {zack_bin}")

        connect_log = mroot / "connect.log"
        cmd = [str(zack_bin), "connect", "--url", self.origin, "--label", label, "--no-daemon"]
        if code_mode:
            cmd.append("--code")
        with open(connect_log, "wb") as lf:
            proc = subprocess.Popen(
                cmd, stdin=subprocess.DEVNULL, stdout=lf, stderr=lf, env=env, cwd=home
            )
        link = None
        typed_code = ""
        for _ in range(200):
            text = connect_log.read_text("utf-8", "replace")
            m = re.search(r"Open http://127\.0\.0\.1:\d+(/connect/\S+)\n", text)
            if m:
                link = m.group(1)
                cm = re.search(r"(?m)^Code (\S+)\s*$", text)
                if cm:
                    typed_code = cm.group(1)
                break
            if proc.poll() is not None:
                break
            time.sleep(0.05)
        if not link:
            proc.kill()
            raise HarnessError(f"zack connect ({name}) produced no approval link:\n{connect_log.read_text()}")

        _, _, page = self.owner_browser("GET", link)
        csrf = _hidden_input(page, "csrf")
        page_text = page.decode("utf-8", "replace")
        form_fields: dict[str, str] = {"csrf": csrf, "action": "approve"}
        if 'name="code"' in page_text:
            # Wait briefly in case `Code ...` flushes right after `Open ...`.
            for _ in range(40):
                cm = re.search(r"(?m)^Code (\S+)\s*$", connect_log.read_text("utf-8", "replace"))
                if cm:
                    typed_code = cm.group(1)
                    break
                time.sleep(0.05)
            form_fields["code"] = typed_code
        form_body = urllib.parse.urlencode(form_fields)
        st, _, approve_body = self.owner_browser(
            "POST", link, form_body, content_type="application/x-www-form-urlencoded"
        )
        approve_text = approve_body.decode("utf-8", "replace")
        if st == 200:
            back = re.search(r'href="(http://127\.0\.0\.1:\d+/zack\?[^"]+)"', approve_text)
            if not back:
                proc.kill()
                raise HarnessError(f"zack connect ({name}) approval page had no loopback link (HTTP 200)")
            to = urllib.parse.urlsplit(html.unescape(back.group(1)))
            cb = http.client.HTTPConnection("127.0.0.1", to.port, timeout=20)
            try:
                cb.request("GET", f"{to.path}?{to.query}")
                cb_resp = cb.getresponse()
                cb_resp.read()
                if cb_resp.status not in (200, 302, 303):
                    proc.kill()
                    raise HarnessError(f"zack connect ({name}) loopback callback failed: HTTP {cb_resp.status}")
            finally:
                cb.close()
        elif st != 303:
            proc.kill()
            raise HarnessError(f"zack connect ({name}) approval failed: HTTP {st}")
        rc = proc.wait(timeout=30)
        out_text = connect_log.read_text("utf-8", "replace")
        if rc != 0:
            raise HarnessError(f"zack connect ({name}) exited {rc}:\n{out_text}")

        profiles = list((zack_home / "profiles").glob("*/profile.json"))
        if len(profiles) != 1:
            raise HarnessError(f"machine {name}: expected 1 profile, found {len(profiles)}")
        prof = json.loads(profiles[0].read_text("utf-8"))

        machine = Machine(
            name=name,
            label=label,
            root=mroot,
            home=home,
            xdg_config=xdg_config,
            zack_home=zack_home,
            claude_dir=claude_dir,
            codex_dir=codex_dir,
            opencode_dir=opencode_dir,
            work_dir=work_dir,
            actor_id=prof["actor_id"],
            connection_id=prof["connection_id"],
            profile_id=prof["profile_id"],
            access_token=prof["access_token"],
            env=env,
            daemon_log=mroot / "daemon.log",
        )
        self.machines[name] = machine
        return machine

    def start_daemon(self, machine: Machine) -> None:
        if machine.daemon is not None and machine.daemon.poll() is None:
            return
        zack_bin = self.zack_bin_dir / "zack"
        sock = machine.zack_home / f"daemon-{machine.profile_id}.sock"
        log_fh = open(machine.daemon_log or (machine.root / "daemon.log"), "ab")
        machine.daemon = subprocess.Popen(
            [str(zack_bin), "--profile", machine.profile_id, "daemon", "--foreground"],
            stdin=subprocess.DEVNULL,
            stdout=log_fh,
            stderr=log_fh,
            env=machine.env,
            cwd=machine.home,
            start_new_session=True,
        )
        log_fh.close()
        deadline = time.monotonic() + 10.0
        while time.monotonic() < deadline:
            if sock.exists():
                return
            if machine.daemon.poll() is not None:
                log_tail = (machine.daemon_log.read_text("utf-8", "replace") if machine.daemon_log else "")[-1000:]
                raise HarnessError(f"zack daemon ({machine.name}) exited early:\n{log_tail}")
            time.sleep(0.05)

    def stop_daemon(self, machine: Machine, force: bool = False) -> None:
        proc = machine.daemon
        if proc is None:
            return
        if proc.poll() is None:
            sig = signal.SIGKILL if force else signal.SIGTERM
            with contextlib.suppress(ProcessLookupError):
                proc.send_signal(sig)
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                with contextlib.suppress(ProcessLookupError):
                    proc.kill()
                proc.wait(timeout=5)
        machine.daemon = None

    def kill_daemon(self, machine: Machine) -> None:
        """Hard crash (SIGKILL) of the daemon process alone (not child sessions)."""
        self.stop_daemon(machine, force=True)

    def inspect_card(self, req_id: str, actor_id: str) -> CardSnapshot:
        """Read every public owner-visible surface for the answered request."""
        req_list = self.owner_op("request.list", {"id": req_id})
        req_json = req_list["items"][0] if req_list.get("items") else None

        inbox_card = None
        for resolved in (True, False):
            inbox = self.owner_op("inbox.list", {"resolved": resolved, "limit": 100})
            for item in inbox.get("items") or []:
                if item.get("subject") == f"request:{req_id}" or item.get("id") == req_id:
                    inbox_card = item
                    break
            if inbox_card is not None:
                break

        html_status = None
        html_text = ""
        url = None
        if req_json and isinstance(req_json.get("url"), str):
            url = req_json["url"]
        elif inbox_card and isinstance(inbox_card.get("url"), str):
            url = inbox_card["url"]
        else:
            url = f"/requests/{req_id}"
        if url:
            cur_url = url
            for _ in range(4):
                st, hdrs, raw = self.owner_browser("GET", cur_url)
                html_status = st
                html_text = raw.decode("utf-8", "replace")
                if st in (301, 302, 303, 307, 308) and hdrs.get("location"):
                    loc = hdrs["location"]
                    cur_url = loc if loc.startswith("/") else urllib.parse.urlsplit(loc).path
                    continue
                break

        dir_res = self.owner_op("directory", {"actor": actor_id})
        dir_sessions: list[dict[str, Any]] = []
        if dir_res.get("items"):
            dir_sessions = list(dir_res["items"][0].get("sessions") or [])

        # Also inspect /api/v1/sync for agent_session rows (how the desktop app reads receipts).
        sync_sessions: list[dict[str, Any]] = []
        cursor: str | None = None
        for _ in range(20):
            sync_path = "/api/v1/sync?since=0&limit=500" + (
                f"&cursor={urllib.parse.quote(cursor)}" if cursor else ""
            )
            st_sync, _, raw_sync = self.owner_browser("GET", sync_path)
            if st_sync != 200:
                break
            page = json.loads(raw_sync)
            for row in page.get("objects") or []:
                if isinstance(row, dict) and row.get("kind") == "agent_session" and isinstance(row.get("data"), dict):
                    sync_sessions.append(row["data"])
            if not page.get("more") or not page.get("cursor"):
                break
            cursor = str(page["cursor"])

        sessions = [*dir_sessions, *sync_sessions]
        receipts_for_req: list[dict[str, Any]] = []
        for sess in sync_sessions:
            for rec in sess.get("receipts") or []:
                if isinstance(rec, dict) and (rec.get("request") == req_id or rec.get("request_id") == req_id):
                    receipts_for_req.append(rec)
        has_fallback_receipt = any(bool(r.get("fallback")) for r in receipts_for_req)

        claims_working, has_any_receipt, evidence = _extract_receipt_signals(
            req_id, req_json, inbox_card, html_text, sessions
        )
        outcome_text = None
        if req_json and isinstance(req_json.get("outcome"), dict):
            outcome_text = req_json["outcome"].get("text")
        late_at = req_json.get("late_at") if isinstance(req_json, dict) else None

        return CardSnapshot(
            request_id=req_id,
            request_state=req_json.get("state") if req_json else None,
            request_rev=req_json.get("rev") if req_json else None,
            outcome_text=outcome_text,
            request_json=req_json,
            inbox_card=inbox_card,
            html_status=html_status,
            html_text=html_text,
            sessions=sessions,
            claims_working=claims_working,
            has_any_receipt=has_any_receipt,
            receipt_evidence=evidence,
            receipts_for_req=receipts_for_req,
            has_fallback_receipt=has_fallback_receipt,
            late_at=late_at,
        )

    def answer_request(self, req_id: str, expected_rev: str, text: str) -> dict[str, Any]:
        return self.owner_op(
            "request.answer",
            {"id": req_id, "expected": expected_rev, "reply": {"type": "answer", "text": text}},
        )

    def stop_request(self, req_id: str, expected_rev: str, reason: str) -> dict[str, Any]:
        return self.owner_op(
            "request.stop",
            {"id": req_id, "expected": expected_rev, "reason": reason},
        )


def evaluate_story(
    expect: StoryExpectation,
    turns_after_answer: list[TurnRecord],
    card: CardSnapshot,
) -> Verdict:
    """Pure black-box evaluator used by BOTH real-client stories and stand-in selftests.

    Priority order of failure classification ensures every injected bug fails for
    the exact right reason:
      1. wrong_machine   - a wake arrived on a forbidden machine (e.g. machine 2)
      2. wrong_session   - a wake hit a stale/cleared session or wrong agent session
      3. duplicate_start - more than expected_wakes wakes occurred
      4. false_working   - card/session claims 'working again' without valid wake proof
      5. lost_answer     - no wake (when expected) or answer text never reached the session
      6. missing_card_receipt - session resumed cleanly but card lacks delivery/working receipt
    """
    wakes = [t for t in turns_after_answer if t.kind == "wake"]
    wake_followups = [t for t in turns_after_answer if t.kind in ("wake", "wake_tool_done")]
    all_answers = list(dict.fromkeys(
        ans for t in wake_followups for ans in t.observed_answers
    ))
    all_states = list(dict.fromkeys(
        st for t in wake_followups for st in t.observed_states
    ))

    reasons: list[str] = []
    code: str | None = None

    def fail(fc: str, msg: str) -> None:
        nonlocal code
        if code is None:
            code = fc
        reasons.append(f"[{fc}] {msg}")

    # 1. Wrong machine check.
    bad_machine_wakes = [
        t for t in wakes
        if t.machine in expect.forbidden_machines or t.machine != expect.expected_machine
    ]
    if bad_machine_wakes:
        machines_seen = sorted({t.machine for t in bad_machine_wakes})
        fail("wrong_machine", f"wake arrived on wrong machine(s) {machines_seen}, expected only {expect.expected_machine}")

    # 2. Wrong session check (cleared session mark or missing original ask history).
    good_machine_wakes = [t for t in wakes if t.machine == expect.expected_machine]
    for w in good_machine_wakes:
        hit_forbidden_ping = [m for m in expect.forbidden_ping_marks if m in w.ping_marks_in_history]
        if hit_forbidden_ping:
            fail("wrong_session", f"wake delivered into cleared/other session carrying ping mark(s) {hit_forbidden_ping}")
        elif expect.require_ask_history and expect.request_id not in w.ask_reqs_in_history:
            fail(
                "wrong_session",
                f"wake session history lacks original ask {expect.request_id} (saw ask_reqs={w.ask_reqs_in_history}, header={w.session_header})",
            )
        elif expect.expected_session_id and w.session_header and w.session_header != expect.expected_session_id:
            fail(
                "wrong_session",
                f"wake session header {w.session_header} != asking session {expect.expected_session_id}",
            )

    # 3. Duplicate start check (a second start is as bad as none).
    max_wakes = expect.expected_wakes
    if len(good_machine_wakes) > max_wakes:
        fail(
            "duplicate_start",
            f"expected at most {max_wakes} wake(s) on {expect.expected_machine}, saw {len(good_machine_wakes)}",
        )

    # Determine whether the right session actually received the answer.
    right_session_woken = (
        len(good_machine_wakes) >= 1
        and not bad_machine_wakes
        and not any(r.startswith("[wrong_session]") for r in reasons)
    )
    answer_delivered = (
        expect.expected_answer is None
        or expect.expected_answer in all_answers
    )

    # 4. False "working again" / forbidden receipt check.
    if expect.forbid_working_receipt and card.claims_working:
        fail(
            "false_working",
            f"card/session falsely claims working again ({card.receipt_evidence}) when request should not be working",
        )
    elif expect.forbid_any_receipt and (card.has_any_receipt or card.receipts_for_req):
        fail(
            "false_working",
            f"card/session published receipt ({card.receipt_evidence}) when none should exist",
        )
    elif card.claims_working and (not right_session_woken or not answer_delivered):
        fail(
            "false_working",
            f"card/session claims working again ({card.receipt_evidence}) but right session did not continue with answer "
            f"(wakes={len(good_machine_wakes)}, observed_answers={all_answers})",
        )

    # 4b. Wake arrived at model without any request id or answer visible.
    missing_wake_lines = [t for t in turns_after_answer if t.kind == "wake_without_request"]
    if missing_wake_lines:
        sample = missing_wake_lines[0].latest_text[:200]
        fail("wake_without_request", f"the model did not see the wake line (latest_text={sample!r})")

    # 5. Lost answer / missing wake check.
    if len(good_machine_wakes) < expect.expected_wakes:
        fail(
            "lost_answer",
            f"expected {expect.expected_wakes} wake(s) on {expect.expected_machine}, saw {len(good_machine_wakes)}",
        )
    elif expect.expected_answer and expect.expected_answer not in all_answers:
        fail(
            "lost_answer",
            f"session woke {len(good_machine_wakes)} time(s) but never received expected answer {expect.expected_answer} (saw {all_answers})",
        )

    # 6. Honest open-session hand-over card check (must be exactly one open_session receipt).
    if expect.require_open_session_card:
        open_recs = [
            r for r in card.receipts_for_req
            if str(r.get("state") or "").lower() == "open_session"
        ]
        if len(card.receipts_for_req) > 1:
            fail(
                "duplicate_start",
                f"expected exactly 1 open_session card receipt, saw {len(card.receipts_for_req)}: {card.receipts_for_req}",
            )
        elif len(open_recs) != 1:
            fail(
                "missing_card_receipt",
                f"expected 1 open_session card receipt, saw {card.receipts_for_req}",
            )
        else:
            rec = open_recs[0]
            if rec.get("working_at"):
                fail("false_working", f"open_session card has unexpected working_at: {rec}")
            elif expect.expected_why and rec.get("why") != expect.expected_why:
                fail(
                    "missing_card_receipt",
                    f"expected open_session why={expect.expected_why!r}, got {rec.get('why')!r}",
                )

    # 7. Positive card receipt check (only when the session actually continued).
    if expect.require_card_receipt and right_session_woken and answer_delivered and not card.has_any_receipt:
        fail(
            "missing_card_receipt",
            f"session continued with answer, but answered card/request/directory shows no delivery or working receipt "
            f"(state={card.request_state})",
        )

    passed = code is None
    metrics = {
        "wakes_total": len(wakes),
        "wakes_expected_machine": len(good_machine_wakes),
        "wakes_wrong_machine": len(bad_machine_wakes),
        "observed_answers": all_answers,
        "observed_states": all_states,
        "card_state": card.request_state,
        "card_claims_working": card.claims_working,
        "card_has_receipt": card.has_any_receipt,
        "card_receipt_count": len(card.receipts_for_req),
        "card_has_fallback_receipt": card.has_fallback_receipt,
        "card_receipt_evidence": card.receipt_evidence[:5],
    }
    if passed:
        summary = (
            f"PASS: wakes={len(good_machine_wakes)} on {expect.expected_machine}, "
            f"answers={all_answers}, card_state={card.request_state}, receipt={card.has_any_receipt}"
        )
    else:
        summary = f"FAIL ({code}): " + "; ".join(reasons)
    return Verdict(
        story_id=expect.story_id,
        passed=passed,
        failure_code=code,
        reasons=reasons,
        summary=summary,
        metrics=metrics,
    )
