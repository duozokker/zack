#!/usr/bin/env python3
"""Deterministic localhost fake model server for Zack black-box day tests.

Supports:
  - Anthropic Messages API:  /<machine>/<client>/v1/messages (+ /count_tokens)
  - OpenAI Responses API:    /<machine>/<client>/v1/responses
  - OpenAI Chat Completions: /<machine>/<client>/v1/chat/completions

Never makes outbound network calls. Tracks every logical conversation turn,
counts session starts and wake deliveries, drives Zack MCP tool calls
(request.ask and request.list) deterministically, supports busy gates (Story C)
and mid-wake callbacks (Story E2).
"""
from __future__ import annotations

import datetime
import http.server
import json
import re
import threading
import time
import uuid
from dataclasses import dataclass, field
from typing import Any, Callable


ASK_RE = re.compile(
    r"\[DAY_ASK\s+req=([0-9a-fA-F-]+)\s+to=([0-9a-fA-F-]+)\s+mark=([A-Za-z0-9_.:-]+)(?:\s+issue=([0-9a-fA-F-]+))?(?:\s+deadline_sec=(\d+))?(?:\s+fallback=([^|\]]+))?\s+q=([^\]]+)\]"
)
READ_RE = re.compile(r"\[DAY_READ\s+req=([0-9a-fA-F-]+)\]")
BUSY_RE = re.compile(r"\[DAY_BUSY\s+gate=([A-Za-z0-9_.:-]+)\]")
PING_RE = re.compile(r"\[DAY_PING\s+mark=([A-Za-z0-9_.:-]+)\]")
COALESCED_WAKE_RE = re.compile(r"Zack:\s*\d+\s+requests\s+changed", re.I)
UUID_RE = re.compile(r"[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}")
ANS_RE = re.compile(r"ANS_[A-Za-z0-9_-]+")
STATE_RE = re.compile(r'"state"\s*:\s*"(answered|withdrawn|revoked|expired|pending|fallback)"')

SIDECAR_SYSTEM_PREFIXES = (
    "You name conversations",
    "Generate a short title",
    "Summarize this conversation",
    "Summarize the following",
    "You are a helpful assistant that generates concise titles",
    "Please write a 5-10 word title",
    "Analyze if this message indicates a new conversation topic",
    "Extract any file paths",
)


def _flatten_text(value: Any) -> str:
    if isinstance(value, str):
        return value
    if isinstance(value, list):
        return "\n".join(_flatten_text(v) for v in value if v is not None)
    if isinstance(value, dict):
        parts: list[str] = []
        for key in ("text", "content", "output", "input", "arguments", "value"):
            if key in value and value[key] is not None:
                parts.append(_flatten_text(value[key]))
        return "\n".join(p for p in parts if p)
    return ""


def _system_text(body: dict[str, Any]) -> str:
    sys_val = body.get("system") or body.get("instructions") or ""
    return _flatten_text(sys_val).strip()


def _extract_messages(body: dict[str, Any], api_kind: str) -> list[dict[str, Any]]:
    """Normalize Anthropic messages / OpenAI responses input / chat messages."""
    raw = body.get("messages") if api_kind != "responses" else body.get("input")
    if raw is None:
        raw = body.get("input") or body.get("messages") or []
    if isinstance(raw, str):
        return [{"role": "user", "kind": "user_text", "text": raw, "raw": raw}]

    out: list[dict[str, Any]] = []
    for item in raw:
        if not isinstance(item, dict):
            continue
        item_type = item.get("type")
        role = item.get("role")
        if role in ("system", "developer"):
            # Clients add notes of their own after the user's line. They are not the turn and must not hide it.
            continue
        if item_type == "function_call_output":
            out.append({
                "role": "tool",
                "kind": "tool_result",
                "text": _flatten_text(item.get("output")),
                "raw": item,
            })
            continue
        if item_type == "function_call":
            out.append({
                "role": "assistant",
                "kind": "tool_use",
                "text": _flatten_text(item.get("arguments")),
                "name": item.get("name", ""),
                "raw": item,
            })
            continue
        if role == "tool":
            out.append({
                "role": "tool",
                "kind": "tool_result",
                "text": _flatten_text(item.get("content")),
                "raw": item,
            })
            continue
        content = item.get("content")
        if isinstance(content, list):
            block_types = {b.get("type") for b in content if isinstance(b, dict)}
            if "tool_result" in block_types and role == "user":
                # Check if there is also non-tool-result user text.
                user_texts = [
                    b.get("text", "")
                    for b in content
                    if isinstance(b, dict) and b.get("type") == "text" and b.get("text", "").strip()
                ]
                tool_texts = [
                    _flatten_text(b.get("content"))
                    for b in content
                    if isinstance(b, dict) and b.get("type") == "tool_result"
                ]
                out.append({
                    "role": "tool",
                    "kind": "tool_result",
                    "text": "\n".join(tool_texts),
                    "raw": item,
                })
                if user_texts:
                    out.append({
                        "role": "user",
                        "kind": "user_text",
                        "text": "\n".join(user_texts),
                        "raw": item,
                    })
                continue
            if "tool_use" in block_types and role == "assistant":
                out.append({
                    "role": "assistant",
                    "kind": "tool_use",
                    "text": _flatten_text(content),
                    "raw": item,
                })
                continue
        text = _flatten_text(content)
        kind = "user_text" if role == "user" else "assistant_text"
        out.append({"role": role or "unknown", "kind": kind, "text": text, "raw": item})
    return out


def _collect_tools(body: dict[str, Any]) -> list[tuple[str | None, str]]:
    """Return list of (namespace, tool_name) exposed to the model."""
    found: list[tuple[str | None, str]] = []
    for tool in body.get("tools") or []:
        if not isinstance(tool, dict):
            continue
        if tool.get("type") == "namespace" or isinstance(tool.get("tools"), list):
            ns = tool.get("name")
            for sub in tool.get("tools") or []:
                if isinstance(sub, dict) and sub.get("name"):
                    found.append((ns, str(sub["name"])))
        elif tool.get("type") == "function" and isinstance(tool.get("function"), dict):
            name = tool["function"].get("name")
            if name:
                found.append((None, str(name)))
        elif tool.get("name"):
            found.append((None, str(tool["name"])))
    return found


def _find_zack_tool(
    tools: list[tuple[str | None, str]],
    want_kind: str,
    *,
    api_kind: str = "",
    raw_tools: list[Any] | None = None,
) -> tuple[str | None, str, str] | None:
    """Find a Zack MCP tool for 'write' (request.ask) or 'read' (request.list).

    Returns (namespace, tool_name, mode) where mode is 'grouped', 'code', or 'opencode_js'.
    """
    # Prefer grouped zack_request if present.
    for ns, name in tools:
        full = f"{ns or ''}__{name}".lower()
        if "zack_request" in full or (ns and "zack" in ns.lower() and "request" in name.lower()):
            return (ns, name, "grouped")
    # OpenCode v2.6 exposes MCP tools inside its JS `execute({code})` sandbox.
    for t in raw_tools or []:
        if isinstance(t, dict) and t.get("name") == "execute":
            props = (t.get("input_schema") or t.get("parameters") or {}).get("properties") or {}
            if "code" in props:
                return (None, "execute", "opencode_js")
    # Fall back to Zack Code Mode apply/execute.
    target = "apply" if want_kind == "write" else "execute"
    for ns, name in tools:
        lower = name.lower()
        ns_l = (ns or "").lower()
        if lower == target or lower.endswith(f"__{target}") or lower.endswith(f"_{target}"):
            if "zack" in lower or "zack" in ns_l or lower == target:
                return (ns, name, "code")
    # Codex Responses API can defer MCP tools behind a `tool_search` entry.
    if api_kind == "responses" and any(
        isinstance(t, dict) and t.get("type") == "tool_search" for t in (raw_tools or [])
    ):
        return ("mcp__zack", "zack_request", "grouped")
    return None


@dataclass
class TurnRecord:
    seq: int
    timestamp: float
    machine: str
    client: str
    api_kind: str
    path: str
    session_header: str | None
    kind: str  # "ask_start", "ask_done", "busy", "ping", "read_start", "read_done", "wake", "wake_tool_done", "wake_without_request", "other"
    ask_reqs_in_history: list[str]
    ask_marks_in_history: list[str]
    ping_marks_in_history: list[str]
    latest_text: str
    observed_answers: list[str]
    latest_observed_answers: list[str]
    observed_states: list[str]
    referenced_reqs: list[str]
    tool_count: int
    stream: bool
    emitted_tool: str | None = None


class FakeModelServer:
    """Thread-safe localhost fake model server shared across all stories."""

    def __init__(self) -> None:
        self._lock = threading.Lock()
        self._seq = 0
        self.turns: list[TurnRecord] = []
        self.raw_count = 0
        self._gates: dict[str, threading.Event] = {}
        self._gate_entered: dict[str, threading.Event] = {}
        self._on_wake_hooks: list[Callable[[TurnRecord], None]] = []
        self._wake_event = threading.Event()
        self._turn_event = threading.Event()
        self._httpd: http.server.ThreadingHTTPServer | None = None
        self._thread: threading.Thread | None = None
        self.port: int = 0

    def start(self) -> int:
        parent = self

        class Handler(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, fmt: str, *args: Any) -> None:
                pass

            def do_GET(self) -> None:
                body = json.dumps({"data": [{"id": "day-mock", "object": "model"}], "models": []}).encode()
                self.send_response(200)
                self.send_header("content-type", "application/json")
                self.send_header("content-length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            do_HEAD = do_GET

            def do_POST(self) -> None:
                parent._handle_post(self)

        self._httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self._httpd.daemon_threads = True
        self.port = self._httpd.server_port
        self._thread = threading.Thread(target=self._httpd.serve_forever, daemon=True)
        self._thread.start()
        return self.port

    def stop(self) -> None:
        if self._httpd is not None:
            self._httpd.shutdown()
            self._httpd.server_close()
            self._httpd = None

    def base_url(self, machine: str, client: str) -> str:
        return f"http://127.0.0.1:{self.port}/{machine}/{client}"

    def reset_events(self) -> None:
        with self._lock:
            self.turns.clear()
            self._on_wake_hooks.clear()
            self._gates.clear()
            self._gate_entered.clear()
            self._wake_event.clear()
            self._turn_event.clear()

    def snapshot_index(self) -> int:
        with self._lock:
            return len(self.turns)

    def turns_since(self, index: int) -> list[TurnRecord]:
        with self._lock:
            return list(self.turns[index:])

    def create_gate(self, gate_id: str) -> tuple[threading.Event, threading.Event]:
        with self._lock:
            entered = threading.Event()
            release = threading.Event()
            self._gate_entered[gate_id] = entered
            self._gates[gate_id] = release
            return entered, release

    def add_on_wake(self, fn: Callable[[TurnRecord], None]) -> None:
        with self._lock:
            self._on_wake_hooks.append(fn)

    def clear_on_wake(self) -> None:
        with self._lock:
            self._on_wake_hooks.clear()

    def wait_for(
        self,
        predicate: Callable[[list[TurnRecord]], bool],
        since_index: int = 0,
        timeout: float = 15.0,
    ) -> list[TurnRecord]:
        deadline = time.monotonic() + timeout
        while True:
            turns = self.turns_since(since_index)
            if predicate(turns):
                return turns
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                return turns
            self._turn_event.wait(timeout=min(0.15, remaining))
            self._turn_event.clear()

    def _parse_route(self, path: str) -> tuple[str, str, str]:
        clean = path.split("?", 1)[0]
        parts = [p for p in clean.split("/") if p]
        machine = "unknown"
        client = "unknown"
        if len(parts) >= 3 and parts[0].startswith("m"):
            machine = parts[0]
            client = parts[1]
        if clean.endswith("/count_tokens"):
            api_kind = "count_tokens"
        elif clean.endswith("/responses"):
            api_kind = "responses"
        elif clean.endswith("/chat/completions"):
            api_kind = "chat"
        elif clean.endswith("/messages"):
            api_kind = "messages"
        else:
            api_kind = "other"
        return machine, client, api_kind

    def _is_sidecar(self, client: str, body: dict[str, Any], tools: list[tuple[str | None, str]]) -> bool:
        if client == "standin":
            return False
        sys_txt = _system_text(body)
        for prefix in SIDECAR_SYSTEM_PREFIXES:
            if sys_txt.startswith(prefix) or prefix in sys_txt[:300]:
                return True
        if len(tools) == 0 and not body.get("stream"):
            return True
        return False

    def _handle_post(self, handler: http.server.BaseHTTPRequestHandler) -> None:
        length = int(handler.headers.get("content-length") or 0)
        raw = handler.rfile.read(length) if length else b"{}"
        try:
            body = json.loads(raw)
        except Exception:
            body = {}

        machine, client, api_kind = self._parse_route(handler.path)
        if api_kind == "count_tokens":
            self._send_json(handler, {"input_tokens": 10})
            return
        if api_kind == "other":
            self._send_json(handler, {})
            return

        tools = _collect_tools(body)
        with self._lock:
            self.raw_count += 1

        if self._is_sidecar(client, body, tools):
            self._send_text_reply(handler, api_kind, body, "day-test-session")
            return

        msgs = _extract_messages(body, api_kind)
        full_text = "\n".join(m["text"] for m in msgs)
        latest = msgs[-1] if msgs else {"role": "user", "kind": "user_text", "text": ""}

        # Clients like Claude Code and Codex often attach extra trailing user blocks
        # (e.g., `# Environment` or `<system-reminder>`). Join all contiguous trailing
        # user_text blocks so our directive markers are never hidden by suffixes.
        trailing_user_parts: list[str] = []
        for m in reversed(msgs):
            if m["kind"] == "user_text":
                trailing_user_parts.append(m["text"])
            else:
                break
        trailing_user_parts.reverse()
        current_user_text = "\n".join(trailing_user_parts)
        latest_text = current_user_text if latest["kind"] == "user_text" else latest["text"]

        ask_matches = list(ASK_RE.finditer(full_text))
        ask_reqs = list(dict.fromkeys(m.group(1) for m in ask_matches))
        ask_marks = list(dict.fromkeys(m.group(3) for m in ask_matches))
        ping_marks = list(dict.fromkeys(m.group(1) for m in PING_RE.finditer(full_text)))
        observed_answers = list(dict.fromkeys(ANS_RE.findall(full_text)))
        latest_observed_answers = list(dict.fromkeys(ANS_RE.findall(latest_text)))
        observed_states = list(dict.fromkeys(STATE_RE.findall(full_text)))
        referenced_reqs = list(dict.fromkeys(UUID_RE.findall(latest_text)))
        session_header = (
            handler.headers.get("x-claude-code-session-id")
            or handler.headers.get("session_id")
            or handler.headers.get("session-id")
            or handler.headers.get("x-day-session-id")
        )

        # Decide turn kind using unfulfilled directive markers in conversation history.
        # This is immune to clients wrapping or suffixing user prompts with environment blocks.
        pending_busy = [
            m for m in BUSY_RE.finditer(full_text)
            if f"BUSY_DONE gate={m.group(1)}" not in full_text
        ]
        pending_ping = [
            m for m in PING_RE.finditer(full_text)
            if f"PING_OK mark={m.group(1)}" not in full_text
        ]
        pending_read = [
            m for m in READ_RE.finditer(full_text)
            if f"READ_OK req={m.group(1)}" not in full_text
        ]
        pending_ask = [
            m for m in ask_matches
            if f"ASKED_OK req={m.group(1)}" not in full_text
        ]

        emitted_tool: str | None = None
        reply_text = "DAY_OK"
        tool_call_spec: dict[str, Any] | None = None
        turn_kind = "other"

        if pending_busy:
            gate_id = pending_busy[-1].group(1)
            turn_kind = "busy"
            reply_text = f"BUSY_DONE gate={gate_id}"
            with self._lock:
                entered = self._gate_entered.get(gate_id)
                release = self._gates.get(gate_id)
            if entered is not None:
                entered.set()
            if release is not None:
                release.wait(timeout=20.0)

        elif pending_ping:
            mark = pending_ping[-1].group(1)
            turn_kind = "ping"
            reply_text = f"PING_OK mark={mark}"

        elif pending_read and latest["kind"] == "tool_result":
            req_id = pending_read[-1].group(1)
            turn_kind = "read_done"
            st_str = ",".join(observed_states) if observed_states else "unknown"
            reply_text = f"READ_OK req={req_id} states={st_str}"

        elif pending_read:
            req_id = pending_read[-1].group(1)
            turn_kind = "read_start"
            tool_info = _find_zack_tool(tools, "read", api_kind=api_kind, raw_tools=body.get("tools"))
            if tool_info is not None:
                ns, tname, mode = tool_info
                if mode == "grouped":
                    args = {"op": "request.list", "input": {"id": req_id}}
                elif mode == "opencode_js":
                    inner = {"op": "request.list", "input": {"id": req_id}}
                    args = {"code": f"return await tools.zack.zack_request({json.dumps(inner)})"}
                else:
                    args = {"reads": [{"op": "request.list", "input": {"id": req_id}}]}
                tool_call_spec = {"namespace": ns, "name": tname, "arguments": args}
                emitted_tool = f"{tname}:request.list"
            else:
                reply_text = f"READ_OK req={req_id} states=no_tool"

        elif pending_ask and latest["kind"] == "tool_result":
            m = pending_ask[-1]
            req_id, mark = m.group(1), m.group(3)
            turn_kind = "ask_done"
            reply_text = f"ASKED_OK req={req_id} mark={mark}"

        elif pending_ask:
            m = pending_ask[-1]
            req_id, to_id, mark, issue_id, deadline_sec, fallback_text, question = (
                m.group(1),
                m.group(2),
                m.group(3),
                m.group(4),
                m.group(5),
                m.group(6),
                m.group(7).strip(),
            )
            turn_kind = "ask_start"
            tool_info = _find_zack_tool(tools, "write", api_kind=api_kind, raw_tools=body.get("tools"))
            if tool_info is not None:
                ns, tname, mode = tool_info
                delta = datetime.timedelta(seconds=int(deadline_sec)) if deadline_sec else datetime.timedelta(hours=2)
                deadline = (
                    datetime.datetime.now(datetime.timezone.utc) + delta
                ).strftime("%Y-%m-%dT%H:%M:%SZ")
                ask_input: dict[str, Any] = {
                    "id": req_id,
                    "to": to_id,
                    "question": question,
                    "deadline": deadline,
                }
                if issue_id:
                    ask_input["issue"] = issue_id
                if fallback_text:
                    ask_input["fallback"] = fallback_text.strip()
                idem = f"day-ask-{req_id[:16]}"
                if mode == "grouped":
                    args = {"op": "request.ask", "input": ask_input, "idempotency_key": idem}
                elif mode == "opencode_js":
                    inner = {"op": "request.ask", "input": ask_input, "idempotency_key": idem}
                    args = {"code": f"return await tools.zack.zack_request({json.dumps(inner)})"}
                else:
                    args = {
                        "writes": [{"op": "request.ask", "input": ask_input}],
                        "idempotency_key": idem,
                    }
                tool_call_spec = {"namespace": ns, "name": tname, "arguments": args}
                emitted_tool = f"{tname}:request.ask"
            else:
                reply_text = f"NO_ZACK_TOOL req={req_id} mark={mark}"

        elif latest["kind"] == "tool_result":
            # Follow-up after a wake's request.list tool call!
            turn_kind = "wake_tool_done"
            # If paginated (`"left": N` with N > 0), keep draining answered requests until left == 0.
            if re.search(r'"left"\s*:\s*[1-9]', latest_text):
                tool_info = _find_zack_tool(tools, "read", api_kind=api_kind, raw_tools=body.get("tools"))
                if tool_info is not None:
                    ns, tname, mode = tool_info
                    read_input = {"answered": True}
                    if mode == "grouped":
                        args = {"op": "request.list", "input": read_input}
                    elif mode == "opencode_js":
                        inner = {"op": "request.list", "input": read_input}
                        args = {"code": f"return await tools.zack.zack_request({json.dumps(inner)})"}
                    else:
                        args = {"reads": [{"op": "request.list", "input": read_input}]}
                    tool_call_spec = {"namespace": ns, "name": tname, "arguments": args}
                    emitted_tool = f"{tname}:request.list"
            if tool_call_spec is None:
                ans_str = ",".join(observed_answers) if observed_answers else "NONE"
                st_str = ",".join(observed_states) if observed_states else "unknown"
                req_str = (ask_reqs[-1] if ask_reqs else (referenced_reqs[-1] if referenced_reqs else "unknown"))
                reply_text = f"CONTINUED_OK req={req_str} answers={ans_str} states={st_str}"

        else:
            # Any other user text message is a WAKE (or resumed follow-up) turn!
            is_coalesced = bool(COALESCED_WAKE_RE.search(latest_text)) or len(referenced_reqs) > 1
            if not is_coalesced and not referenced_reqs and not latest_observed_answers:
                # Never silently fall back to ask_reqs[-1]: surface hidden/missing wake lines clearly.
                turn_kind = "wake_without_request"
                reply_text = "NO_WAKE_REQUEST"
            else:
                turn_kind = "wake"
                target_req = referenced_reqs[0] if referenced_reqs else None
                # If the answer isn't already visible in this wake message, read it via Zack MCP!
                if is_coalesced or (not latest_observed_answers and target_req is not None):
                    tool_info = _find_zack_tool(tools, "read", api_kind=api_kind, raw_tools=body.get("tools"))
                    if tool_info is not None:
                        ns, tname, mode = tool_info
                        read_input = {"answered": True} if is_coalesced else {"id": target_req}
                        if mode == "grouped":
                            args = {"op": "request.list", "input": read_input}
                        elif mode == "opencode_js":
                            inner = {"op": "request.list", "input": read_input}
                            args = {"code": f"return await tools.zack.zack_request({json.dumps(inner)})"}
                        else:
                            args = {"reads": [{"op": "request.list", "input": read_input}]}
                        tool_call_spec = {"namespace": ns, "name": tname, "arguments": args}
                        emitted_tool = f"{tname}:request.list"
                if tool_call_spec is None:
                    ans_str = ",".join(observed_answers) if observed_answers else "NONE"
                    st_str = ",".join(observed_states) if observed_states else "unknown"
                    reply_text = f"CONTINUED_OK req={target_req or 'unknown'} answers={ans_str} states={st_str}"

        with self._lock:
            self._seq += 1
            rec = TurnRecord(
                seq=self._seq,
                timestamp=time.monotonic(),
                machine=machine,
                client=client,
                api_kind=api_kind,
                path=handler.path,
                session_header=session_header,
                kind=turn_kind,
                ask_reqs_in_history=ask_reqs,
                ask_marks_in_history=ask_marks,
                ping_marks_in_history=ping_marks,
                latest_text=latest_text[:1000],
                observed_answers=observed_answers,
                latest_observed_answers=latest_observed_answers,
                observed_states=observed_states,
                referenced_reqs=referenced_reqs,
                tool_count=len(tools),
                stream=bool(body.get("stream")),
                emitted_tool=emitted_tool,
            )
            self.turns.append(rec)
            hooks = list(self._on_wake_hooks) if turn_kind == "wake" else []
            if turn_kind == "wake":
                self._wake_event.set()
            self._turn_event.set()

        for fn in hooks:
            try:
                fn(rec)
            except Exception:
                pass

        if tool_call_spec is not None:
            self._send_tool_call(handler, api_kind, body, tool_call_spec)
        else:
            self._send_text_reply(handler, api_kind, body, reply_text)

    def _send_json(self, handler: http.server.BaseHTTPRequestHandler, obj: dict[str, Any]) -> None:
        raw = json.dumps(obj).encode()
        handler.send_response(200)
        handler.send_header("content-type", "application/json")
        handler.send_header("content-length", str(len(raw)))
        handler.end_headers()
        handler.wfile.write(raw)

    def _send_sse(self, handler: http.server.BaseHTTPRequestHandler, events: list[tuple[str | None, Any]]) -> None:
        chunks: list[str] = []
        for ev_name, payload in events:
            if ev_name is not None:
                chunks.append(f"event: {ev_name}\n")
            data = payload if isinstance(payload, str) else json.dumps(payload)
            chunks.append(f"data: {data}\n\n")
        raw = "".join(chunks).encode()
        handler.send_response(200)
        handler.send_header("content-type", "text/event-stream")
        handler.send_header("cache-control", "no-cache")
        handler.send_header("content-length", str(len(raw)))
        handler.end_headers()
        handler.wfile.write(raw)

    def _send_text_reply(
        self,
        handler: http.server.BaseHTTPRequestHandler,
        api_kind: str,
        body: dict[str, Any],
        text: str,
    ) -> None:
        model = body.get("model") or "day-mock"
        if api_kind == "messages":
            msg = {
                "id": f"msg_{uuid.uuid4().hex[:12]}",
                "type": "message",
                "role": "assistant",
                "model": model,
                "content": [],
                "stop_reason": None,
                "stop_sequence": None,
                "usage": {"input_tokens": 1, "output_tokens": 1},
            }
            if not body.get("stream"):
                msg["content"] = [{"type": "text", "text": text}]
                msg["stop_reason"] = "end_turn"
                self._send_json(handler, msg)
                return
            self._send_sse(handler, [
                ("message_start", {"type": "message_start", "message": msg}),
                ("content_block_start", {"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
                ("content_block_delta", {"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": text}}),
                ("content_block_stop", {"type": "content_block_stop", "index": 0}),
                ("message_delta", {"type": "message_delta", "delta": {"stop_reason": "end_turn", "stop_sequence": None}, "usage": {"output_tokens": 1}}),
                ("message_stop", {"type": "message_stop"}),
            ])
        elif api_kind == "responses":
            rid = f"resp_{uuid.uuid4().hex[:12]}"
            mid = f"msg_{uuid.uuid4().hex[:12]}"
            item = {
                "type": "message",
                "id": mid,
                "role": "assistant",
                "status": "completed",
                "content": [{"type": "output_text", "text": text, "annotations": []}],
            }
            if not body.get("stream", True):
                self._send_json(handler, {
                    "id": rid,
                    "object": "response",
                    "status": "completed",
                    "output": [item],
                    "usage": {"input_tokens": 1, "output_tokens": 1, "total_tokens": 2},
                })
                return
            self._send_sse(handler, [
                ("response.created", {"type": "response.created", "response": {"id": rid, "status": "in_progress", "output": []}}),
                ("response.output_item.added", {"type": "response.output_item.added", "output_index": 0, "item": {**item, "status": "in_progress", "content": []}}),
                ("response.output_text.delta", {"type": "response.output_text.delta", "output_index": 0, "content_index": 0, "item_id": mid, "delta": text}),
                ("response.output_item.done", {"type": "response.output_item.done", "output_index": 0, "item": item}),
                ("response.completed", {"type": "response.completed", "response": {"id": rid, "status": "completed", "output": [item], "usage": {"input_tokens": 1, "output_tokens": 1, "total_tokens": 2, "input_tokens_details": {"cached_tokens": 0}, "output_tokens_details": {"reasoning_tokens": 0}}}}),
            ])
        else:  # chat completions
            cid = f"chatcmpl_{uuid.uuid4().hex[:12]}"
            if not body.get("stream"):
                self._send_json(handler, {
                    "id": cid,
                    "object": "chat.completion",
                    "created": int(time.time()),
                    "model": model,
                    "choices": [{"index": 0, "message": {"role": "assistant", "content": text}, "finish_reason": "stop"}],
                    "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2},
                })
                return
            self._send_sse(handler, [
                (None, {"id": cid, "object": "chat.completion.chunk", "created": int(time.time()), "model": model, "choices": [{"index": 0, "delta": {"role": "assistant", "content": text}, "finish_reason": None}]}),
                (None, {"id": cid, "object": "chat.completion.chunk", "created": int(time.time()), "model": model, "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]}),
                (None, "[DONE]"),
            ])

    def _send_tool_call(
        self,
        handler: http.server.BaseHTTPRequestHandler,
        api_kind: str,
        body: dict[str, Any],
        spec: dict[str, Any],
    ) -> None:
        model = body.get("model") or "day-mock"
        ns = spec.get("namespace")
        name = spec["name"]
        args_json = json.dumps(spec["arguments"])
        call_id = f"toolu_{uuid.uuid4().hex[:12]}"

        if api_kind == "messages":
            msg = {
                "id": f"msg_{uuid.uuid4().hex[:12]}",
                "type": "message",
                "role": "assistant",
                "model": model,
                "content": [],
                "stop_reason": None,
                "stop_sequence": None,
                "usage": {"input_tokens": 1, "output_tokens": 1},
            }
            if not body.get("stream"):
                msg["content"] = [{"type": "tool_use", "id": call_id, "name": name, "input": spec["arguments"]}]
                msg["stop_reason"] = "tool_use"
                self._send_json(handler, msg)
                return
            self._send_sse(handler, [
                ("message_start", {"type": "message_start", "message": msg}),
                ("content_block_start", {"type": "content_block_start", "index": 0, "content_block": {"type": "tool_use", "id": call_id, "name": name, "input": {}}}),
                ("content_block_delta", {"type": "content_block_delta", "index": 0, "delta": {"type": "input_json_delta", "partial_json": args_json}}),
                ("content_block_stop", {"type": "content_block_stop", "index": 0}),
                ("message_delta", {"type": "message_delta", "delta": {"stop_reason": "tool_use", "stop_sequence": None}, "usage": {"output_tokens": 1}}),
                ("message_stop", {"type": "message_stop"}),
            ])
        elif api_kind == "responses":
            rid = f"resp_{uuid.uuid4().hex[:12]}"
            item: dict[str, Any] = {
                "type": "function_call",
                "id": f"fc_{uuid.uuid4().hex[:12]}",
                "call_id": call_id,
                "name": name,
                "arguments": args_json,
                "status": "completed",
            }
            if ns:
                item["namespace"] = ns
            if not body.get("stream", True):
                self._send_json(handler, {
                    "id": rid,
                    "object": "response",
                    "status": "completed",
                    "output": [item],
                    "usage": {"input_tokens": 1, "output_tokens": 1, "total_tokens": 2},
                })
                return
            self._send_sse(handler, [
                ("response.created", {"type": "response.created", "response": {"id": rid, "status": "in_progress", "output": []}}),
                ("response.output_item.added", {"type": "response.output_item.added", "output_index": 0, "item": item}),
                ("response.output_item.done", {"type": "response.output_item.done", "output_index": 0, "item": item}),
                ("response.completed", {"type": "response.completed", "response": {"id": rid, "status": "completed", "output": [item], "usage": {"input_tokens": 1, "output_tokens": 1, "total_tokens": 2, "input_tokens_details": {"cached_tokens": 0}, "output_tokens_details": {"reasoning_tokens": 0}}}}),
            ])
        else:  # chat completions
            cid = f"chatcmpl_{uuid.uuid4().hex[:12]}"
            tc = {"index": 0, "id": call_id, "type": "function", "function": {"name": name, "arguments": args_json}}
            if not body.get("stream"):
                self._send_json(handler, {
                    "id": cid,
                    "object": "chat.completion",
                    "created": int(time.time()),
                    "model": model,
                    "choices": [{"index": 0, "message": {"role": "assistant", "content": None, "tool_calls": [tc]}, "finish_reason": "tool_calls"}],
                    "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2},
                })
                return
            self._send_sse(handler, [
                (None, {"id": cid, "object": "chat.completion.chunk", "created": int(time.time()), "model": model, "choices": [{"index": 0, "delta": {"role": "assistant", "tool_calls": [tc]}, "finish_reason": None}]}),
                (None, {"id": cid, "object": "chat.completion.chunk", "created": int(time.time()), "model": model, "choices": [{"index": 0, "delta": {}, "finish_reason": "tool_calls"}]}),
                (None, "[DONE]"),
            ])
