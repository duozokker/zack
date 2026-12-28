#!/usr/bin/env python3
"""A model that answers by rule, for Claude Code (/v1/messages), Codex (/v1/responses) and OpenCode.

    model.py LOG PORTFILE

A user text with `DO {"name":...,"arguments":{...}}` becomes that tool call. The line with which Zack
wakes a session becomes a read of that request, or of all requests if it says so. An answer `THEN touch PATH`
becomes a command in the client's shell, if the client offers one. `THINK 9` takes nine seconds. Everything else is
answered with `ok`. LOG gets one JSON line per request: who asked, what the user said last and what came back.
"""
import json, re, sys, threading, time, uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

LOG, PORTFILE = sys.argv[1], sys.argv[2]
LOCK = threading.Lock()
WAKE = re.compile(r"Zack: requests? ([0-9a-f-]{36})")
MULTI = re.compile(r"Zack: requests ([0-9a-f-]{36}(?:,\s*[0-9a-f-]{36})+)")
ALL = re.compile(r"Zack: \d+ requests changed")
SHELLS = ("Bash", "bash", "shell", "exec_command", "shell_command")


def texts(content):
    if isinstance(content, str):
        return [content]
    return [p["text"] for p in content or [] if isinstance(p, dict) and isinstance(p.get("text"), str)]


def turns(body):
    """(role, text, is a tool result) in order, for both wire formats."""
    out = []
    for m in body.get("messages") or []:
        if m.get("role") in ("system", "developer"):
            continue
        content = m.get("content")
        result = isinstance(content, list) and any(p.get("type") == "tool_result" for p in content if isinstance(p, dict))
        # What a tool said is one level further down.
        inner = [t for p in content if p.get("type") == "tool_result" for t in texts(p.get("content"))] if result else []
        out.append((m.get("role"), "\n".join(texts(content) + inner), result))
    for m in body.get("input") or [] if isinstance(body.get("input"), list) else []:
        kind = m.get("type", "message")
        if kind == "message" and m.get("role") in ("system", "developer"):
            continue
        if kind.endswith("_call_output"):
            out.append(("tool", json.dumps(m.get("output")), True))
        elif kind == "message":
            out.append((m.get("role"), "\n".join(texts(m.get("content"))), False))
        elif kind.endswith("_call"):
            out.append(("assistant", "", False))
    return out


def tools(body):
    for t in body.get("tools") or []:
        if t.get("tools"):
            yield from ((t.get("name"), x.get("name")) for x in t["tools"])
        else:
            yield None, t.get("name") or (t.get("function") or {}).get("name") or ""


def after(body, text):
    """What the model does with what a tool said."""
    touch = re.search(r"THEN touch ([\w/.-]+)", text)
    if touch:
        command = f"touch {touch[1]}"
        for space, name in tools(body):
            if name in SHELLS:
                arguments = {"cmd": command} if name == "exec_command" else {"command": command, "description": "Touch"}
                return {"name": name, "arguments": arguments, "space": space}
        if "execute" in {name for _, name in tools(body)}:
            code = f"return await tools.shell({json.dumps({'command': command, 'description': 'Touch'})})"
            return {"name": "execute", "arguments": {"touch": touch[1]}, "space": None, "input": {"code": code}}
    if re.search(r'left\W+[1-9]', text):
        want = {"op": "request.list", "input": {"answered": True}}
        for space, name in tools(body):
            if name.endswith("zack_request"):
                return {"name": name, "arguments": want, "space": space}
    return None


def plan(body):
    """The tool call that the last user text asks for, unless it is already answered."""
    seen = [t for t in turns(body) if t[0] in ("user", "assistant", "tool")]
    said = ""
    for role, text, result in reversed(seen):
        if result:
            return after(body, text), "after a tool", False
        if role == "assistant":
            break
        said = text + "\n" + said
    want, is_wake = None, False
    asked, woken = re.search(r"DO (\{.*\})", said), WAKE.search(said)
    if ALL.search(said) or MULTI.search(said):
        is_wake = True
        want = {"name": "zack_request", "arguments": {"op": "request.list", "input": {"answered": True}}}
    elif woken:
        is_wake = True
        want = {"name": "zack_request", "arguments": {"op": "request.list", "input": {"id": woken[1]}}}
    elif asked:
        want = json.loads(asked[1])
    if want:
        for space, name in tools(body):
            if name == want["name"] or name.endswith("__" + want["name"]) or name.endswith("_" + want["name"]):
                return {**want, "space": space, "name": name}, said, is_wake
        # Codex and OpenCode can hide the tools of a server behind one of their own.
        names = {name for _, name in tools(body)} | {t.get("type") for t in body.get("tools") or []}
        if "tool_search" in names:
            return {**want, "space": "mcp__zack"}, said, is_wake
        if "execute" in names:
            code = f"return await tools.zack.{want['name']}({json.dumps(want['arguments'])})"
            return {**want, "space": None, "name": "execute", "input": {"code": code}}, said, is_wake
    return None, said, is_wake


def sse(events):
    return "".join(f"event: {k}\ndata: {json.dumps({'type': k, **v})}\n\n" for k, v in events).encode()


def messages(body, call):
    head = {"id": "msg_" + uuid.uuid4().hex, "type": "message", "role": "assistant", "model": body.get("model"),
            "stop_reason": None, "stop_sequence": None, "usage": {"input_tokens": 1, "output_tokens": 1}}
    if not body.get("stream"):
        return json.dumps({**head, "content": [{"type": "text", "text": "ok"}], "stop_reason": "end_turn"}).encode(), "application/json"
    if call:
        block = {"type": "tool_use", "id": "toolu_" + uuid.uuid4().hex, "name": call["name"], "input": {}}
        delta, stop = {"type": "input_json_delta", "partial_json": json.dumps(call.get("input") or call["arguments"])}, "tool_use"
    else:
        block, delta, stop = {"type": "text", "text": ""}, {"type": "text_delta", "text": "ok"}, "end_turn"
    return sse([("message_start", {"message": {**head, "content": []}}),
                ("content_block_start", {"index": 0, "content_block": block}),
                ("content_block_delta", {"index": 0, "delta": delta}),
                ("content_block_stop", {"index": 0}),
                ("message_delta", {"delta": {"stop_reason": stop, "stop_sequence": None}, "usage": {"output_tokens": 1}}),
                ("message_stop", {})]), "text/event-stream"


def responses(call):
    ident = "resp_" + uuid.uuid4().hex
    item = {"type": "message", "id": "msg_" + uuid.uuid4().hex, "role": "assistant", "status": "completed",
            "content": [{"type": "output_text", "text": "ok", "annotations": []}]}
    if call:
        item = {"type": "function_call", "id": "fc_" + uuid.uuid4().hex, "call_id": "call_" + uuid.uuid4().hex,
                "name": call["name"], "arguments": json.dumps(call.get("input") or call["arguments"]), "status": "completed"}
        if call["space"]:
            item["namespace"] = call["space"]
    usage = {"input_tokens": 1, "output_tokens": 1, "total_tokens": 2,
             "input_tokens_details": {"cached_tokens": 0}, "output_tokens_details": {"reasoning_tokens": 0}}
    return sse([("response.created", {"response": {"id": ident, "status": "in_progress", "output": []}}),
                ("response.output_item.done", {"output_index": 0, "item": item}),
                ("response.completed", {"response": {"id": ident, "status": "completed", "output": [item], "usage": usage}})]), "text/event-stream"


class Model(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def reply(self, body, kind="application/json"):
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        self.reply(b'{"data":[{"id":"fake","object":"model"}],"models":[]}')

    do_HEAD = do_GET

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers.get("Content-Length") or 0)) or b"{}")
        path = self.path.split("?")[0]
        if path.endswith("/count_tokens"):
            return self.reply(b'{"input_tokens":10}')
        call, said, is_wake = plan(body)
        slow = re.search(r"THINK (\d+)", said)
        if slow:
            time.sleep(int(slow[1]))
        who = next((self.headers[h] for h in ("x-claude-code-session-id", "session_id", "session-id") if self.headers.get(h)), None)
        last = (turns(body) or [("", "", False)])[-1]
        line = {"at": round(time.time(), 2), "path": path, "session": who, "said": said[-1200:],
                "wake": is_wake, "turns": len(turns(body)), "tools": [name for _, name in tools(body)],
                "call": call and call["arguments"], "heard": last[1][-8000:] if last[2] else None}
        with LOCK, open(LOG, "a") as out:
            out.write(json.dumps(line) + "\n")
        self.reply(*(responses(call) if path.endswith("/responses") else messages(body, call)))


server = ThreadingHTTPServer(("127.0.0.1", 0), Model)
with open(PORTFILE, "w") as out:
    out.write(str(server.server_port))
server.serve_forever()
