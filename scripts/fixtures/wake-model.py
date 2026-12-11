"""Loopback-only model for tests of the real Claude and Codex session transports."""
import gzip
import json
import os
import shlex
import time
import uuid
from datetime import datetime, timedelta, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

root = Path(os.environ["PROOF_ROOT"])


class Model(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def send_events(self, events, named):
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        for index, (kind, fields) in enumerate(events):
            if named:
                self.wfile.write(f"event: {kind}\n".encode())
            else:
                fields["sequence_number"] = index
            payload = json.dumps({"type": kind, **fields})
            self.wfile.write(f"data: {payload}\n\n".encode())
        self.wfile.flush()

    def do_POST(self):
        raw = self.rfile.read(int(self.headers["Content-Length"]))
        if self.headers.get("Content-Encoding") == "gzip":
            raw = gzip.decompress(raw)
        body = json.loads(raw)
        if "count_tokens" in self.path:
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            self.wfile.write(b'{"input_tokens":23}')
        elif "messages" in body:
            self.claude(body)
        else:
            self.codex(body)

    def claude(self, body):
        data = root / "cc-mid"
        source = json.dumps(body["messages"])
        wake = ("Zack reference data." in source and (data / "req-id").exists()
                and (data / "req-id").read_text() in source)
        if "midturn-781" in source and body.get("tools") and not wake:
            (data / "model-busy").touch()
            for _ in range(120):
                if (data / "answered").exists():
                    break
                time.sleep(0.5)
        answer = "MIDTURN-CLAUDE-CONTINUED" if wake else "MIDTURN-CLAUDE-BEFORE-STOP"
        message = dict(id="msg_" + uuid.uuid4().hex, type="message", role="assistant",
                       model=body["model"], content=[], stop_reason=None,
                       stop_sequence=None, usage=dict(input_tokens=23, output_tokens=0))
        if not body.get("stream"):
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            message.update(content=[dict(type="text", text=answer)], stop_reason="end_turn")
            self.wfile.write(json.dumps(message).encode())
            return
        self.send_events([
            ("message_start", dict(message=message)),
            ("content_block_start", dict(index=0, content_block=dict(type="text", text=""))),
            ("content_block_delta", dict(index=0, delta=dict(type="text_delta", text=answer))),
            ("content_block_stop", dict(index=0)),
            ("message_delta", dict(delta=dict(stop_reason="end_turn", stop_sequence=None),
                                   usage=dict(output_tokens=3))),
            ("message_stop", {}),
        ], named=True)

    def codex(self, body):
        inputs = body.get("input", [])
        source = json.dumps(inputs)
        called = any(x.get("type") in ("function_call_output", "custom_tool_call_output") for x in inputs if isinstance(x, dict))
        wake = "Zack reference data." in source and "outcome" in source
        namespace = next((t["name"] for t in body.get("tools", []) if "zack" in t.get("name", "")
                          and any(c.get("name") == "execute" for c in t.get("tools", []))), None)
        identifier = uuid.uuid4().hex
        shell = any(t.get("name") == "exec_command" for t in body.get("tools", []))
        if (namespace or shell) and "incident-fixture-412" in source and not called and not wake:
            deadline = (datetime.now(timezone.utc) + timedelta(hours=2)).isoformat()
            request = dict(instruction="Check the fixture export", where="scratch workspace", deadline=deadline)
            code = f"const r=await zack.request.takeover({json.dumps(request)});text(r.id)"
            if namespace:
                tool = dict(namespace=namespace, name="execute")
                args = dict(code=code)
            else:
                cli = (root / "fixture-cli-path").read_text()
                argv = [cli, "request", "takeover", "--instruction", request["instruction"],
                        "--where", request["where"], "--deadline", deadline, "--json"]
                tool = dict(name="exec_command")
                args = dict(cmd=shlex.join(argv), sandbox_permissions="require_escalated",
                            justification="File the disposable local Zack takeover requested in this test.")
            item = dict(type="function_call", **tool, call_id="call_"+identifier,
                        id="fc_"+identifier, arguments=json.dumps(args), status="completed")
            deltas = []
            initial = dict(arguments="")
        else:
            text = "INCIDENT-AFTER-ANSWER" if wake else "INCIDENT-WAITING" if called else "INCIDENT-READY"
            item = dict(type="message", id="msg_"+identifier, status="completed", role="assistant",
                        content=[dict(type="output_text", text=text, annotations=[])])
            deltas = [("response.output_text.delta", dict(item_id=item["id"], output_index=0, content_index=0, delta=text))]
            initial = dict(content=[])
        response = dict(id="resp_"+identifier, object="response", created_at=int(time.time()), status="completed",
                        model=body.get("model", "gpt-5.4"), output=[item],
                        usage=dict(input_tokens=12, output_tokens=2, total_tokens=14))
        self.send_events([
            ("response.created", dict(response={**response, "status": "in_progress", "output": []})),
            ("response.output_item.added", dict(output_index=0, item={**item, **initial, "status": "in_progress"})),
            *deltas,
            ("response.output_item.done", dict(output_index=0, item=item)),
            ("response.completed", dict(response=response)),
        ], named=False)


if __name__ == "__main__":
    with ThreadingHTTPServer(("127.0.0.1", 0), Model) as server:
        (root / "cc-mid").mkdir(exist_ok=True)
        (root / "cc-mid" / "url").write_text(f"http://127.0.0.1:{server.server_port}")
        server.serve_forever()
