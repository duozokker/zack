#!/usr/bin/env python3
"""Self-check of the day test using small behavioral stand-ins.

Runs against the REAL zack-server, REAL Postgres, REAL FakeModelServer, and the
EXACT SAME `evaluate_story()` oracle as the real-client stories:
  1. `good` stand-in           -> MUST PASS Stories A, B, C, D, E, F, G, H, I
  2. `double_start` stand-in   -> MUST FAIL with failure_code == "duplicate_start"
  3. `wrong_session` stand-in  -> MUST FAIL Story D with "wrong_session" and Story I with "wrong_machine"
  4. `lost_answer` stand-in    -> MUST FAIL with failure_code == "lost_answer"
  5. `false_working` stand-in  -> MUST FAIL with failure_code == "false_working"
"""
from __future__ import annotations

import datetime
import json
import pathlib
import sys
import threading
import time
import urllib.request
import uuid
from dataclasses import dataclass, field
from typing import Any

from fake_model import FakeModelServer
from harness import (
    CardSnapshot,
    DayHarness,
    HarnessError,
    Machine,
    StoryExpectation,
    Verdict,
    evaluate_story,
    safe_work_parent,
)


@dataclass
class StandInSession:
    session_id: str
    machine: Machine
    messages: list[dict[str, Any]] = field(default_factory=list)
    open: bool = False
    busy_gate: threading.Event | None = None
    active_session_id: str | None = None  # Changes after /clear while process stays alive


class StandInSystem:
    """Minimal behavioral stand-in speaking real HTTP to zack-server and FakeModelServer.

    `fault` selects one behavior:
      - "good":          honors the full Zack promise
      - "double_start":  wakes the session twice on one answer
      - "wrong_session": wakes cleared session S2 (Story D) and machine 2 (Story I)
      - "lost_answer":   drops the answer (or wakes without fetching the answer text)
      - "false_working": reports 'working again' on the card without actually waking the session
    """

    def __init__(self, harness: DayHarness, fault: str = "good") -> None:
        self.harness = harness
        self.fault = fault
        # Durable per-machine ask table + delivery journal (in memory here, keyed by machine).
        self.asks: dict[str, dict[str, Any]] = {}  # req_id -> metadata
        self.delivered: set[str] = set()
        self.sessions: dict[str, StandInSession] = {}
        self.receipts: dict[str, dict[str, Any]] = {}  # req_id -> receipt reported to card/session
        self.daemon_up: dict[str, bool] = {}

    def _call_model(
        self,
        machine_name: str,
        session_id: str,
        messages: list[dict[str, Any]],
        include_zack_tool: bool = True,
    ) -> dict[str, Any]:
        url = f"{self.harness.model.base_url(machine_name, 'standin')}/v1/messages"
        tools = []
        if include_zack_tool:
            tools = [
                {
                    "name": "mcp__zack__zack_request",
                    "description": "Zack request tool",
                    "input_schema": {"type": "object"},
                }
            ]
        payload = {
            "model": "day-mock",
            "stream": False,
            "tools": tools,
            "messages": messages,
        }
        req = urllib.request.Request(
            url,
            method="POST",
            data=json.dumps(payload).encode("utf-8"),
            headers={
                "content-type": "application/json",
                "x-day-session-id": session_id,
            },
        )
        with urllib.request.urlopen(req, timeout=25) as resp:
            return json.loads(resp.read().decode("utf-8"))

    def _exec_zack_tool(self, machine: Machine, tool_input: dict[str, Any]) -> dict[str, Any]:
        op = tool_input["op"]
        op_input = tool_input["input"]
        idem = tool_input.get("idempotency_key")
        st, body = self.harness.agent_op_raw(machine, op, op_input, idem_key=idem)
        if st not in (200, 202):
            raise HarnessError(f"standin tool {op} failed: HTTP {st} {body}")
        return body

    def run_turn(self, sess: StandInSession, user_text: str, *, allow_tool: bool = True) -> None:
        sess.messages.append({"role": "user", "content": user_text})
        reply = self._call_model(sess.machine.name, sess.session_id, sess.messages, include_zack_tool=allow_tool)
        content = reply.get("content") or []
        sess.messages.append({"role": "assistant", "content": content})
        for block in content:
            if isinstance(block, dict) and block.get("type") == "tool_use":
                tool_res = self._exec_zack_tool(sess.machine, block["input"])
                sess.messages.append({
                    "role": "user",
                    "content": [{
                        "type": "tool_result",
                        "tool_use_id": block["id"],
                        "content": json.dumps(tool_res),
                    }],
                })
                followup = self._call_model(sess.machine.name, sess.session_id, sess.messages, include_zack_tool=allow_tool)
                sess.messages.append({"role": "assistant", "content": followup.get("content") or []})

    def ask(self, machine: Machine, req_id: str, question: str, *, keep_open: bool = False) -> StandInSession:
        sid = str(uuid.uuid4())
        sess = StandInSession(session_id=sid, machine=machine, open=keep_open, active_session_id=sid)
        self.sessions[sid] = sess
        self.asks[req_id] = {
            "machine": machine.name,
            "session_id": sid,
            "actor_id": machine.actor_id,
        }
        prompt = f"[DAY_ASK req={req_id} to={self.harness.owner_id} mark=standin q={question}]"
        self.run_turn(sess, prompt)
        return sess

    def deliver_pending_for(self, machine: Machine, req_id: str, *, cleared_sibling: StandInSession | None = None, other_machine_sess: StandInSession | None = None) -> None:
        """Simulate the local daemon observing the server signal on `machine` and waking."""
        if not self.daemon_up.get(machine.name, True):
            return
        ask = self.asks.get(req_id)

        # Inspect real server state for this request.
        st, body = self.harness.agent_op_raw(machine, "request.list", {"id": req_id})
        if st != 200 or not body.get("data", {}).get("items"):
            return
        req_row = body["data"]["items"][0]
        state = req_row.get("state")

        if state == "withdrawn":
            # Good daemon does not wake with a phantom answer or claim working again.
            return
        if state != "answered":
            return

        if self.fault == "false_working":
            # Bug: eagerly marks 'working again' without waking the model!
            self.receipts[req_id] = {
                "request_id": req_id,
                "status": "working",
                "text": f"Delivered to {machine.label}, working again",
            }
            return

        if self.fault == "lost_answer":
            # Bug: drops the answer completely (never wakes).
            return

        if self.fault == "wrong_session":
            # Bug 1 (Story D): wakes the cleared sibling S2 instead of S1.
            if cleared_sibling is not None and ask and ask["machine"] == machine.name:
                self.run_turn(cleared_sibling, f"Zack: request {req_id} answered. Read it with request.list.")
                return
            # Bug 2 (Story I): another machine signed in as the same agent wakes even though it didn't ask!
            if other_machine_sess is not None and ask and ask["machine"] != machine.name:
                self.run_turn(other_machine_sess, f"Zack: request {req_id} answered. Read it with request.list.")
                return

        # Only the machine that owns the ask wakes.
        if not ask or ask["machine"] != machine.name:
            return
        if req_id in self.delivered:
            return

        target = self.sessions[ask["session_id"]]
        wake_text = f"Zack: request {req_id} answered. Read it with request.list."

        if self.fault == "double_start":
            # Bug: delivers once AND spawns a duplicate resume!
            self.run_turn(target, wake_text)
            self.run_turn(target, wake_text)
            self.delivered.add(req_id)
            self.receipts[req_id] = {"request_id": req_id, "status": "working", "text": f"Working again on {machine.label}"}
            return

        # Good behavior: exactly once to the exact session that asked, then record verified receipt!
        self.delivered.add(req_id)
        self.run_turn(target, wake_text)
        self.receipts[req_id] = {
            "request_id": req_id,
            "status": "working",
            "text": f"Delivered to {machine.label}, working again",
        }

    def card_with_receipt(self, req_id: str, actor_id: str) -> CardSnapshot:
        """Read real zack-server card and overlay stand-in's session receipt (as session.beat does)."""
        snap = self.harness.inspect_card(req_id, actor_id)
        rec = self.receipts.get(req_id)
        if rec:
            recs = rec if isinstance(rec, list) else [rec]
            snap.sessions = [*snap.sessions, {"id": "standin", "receipts": recs}]
            snap.receipts_for_req = [*snap.receipts_for_req, *recs]
            snap.has_any_receipt = True
            for r in recs:
                if r.get("status") in ("working", "taken", "delivered", "resumed") or r.get("working_at"):
                    snap.claims_working = True
                snap.receipt_evidence = [*snap.receipt_evidence, f"standin:{r.get('text') or r.get('state')}"]
        return snap


def _run_standin_story_a(harness: DayHarness, m1: Machine, m2: Machine, fault: str) -> Verdict:
    sys_si = StandInSystem(harness, fault=fault)
    req_id = str(uuid.uuid4())
    ans = f"ANS_SI_A_{uuid.uuid4().hex[:8]}"
    sess = sys_si.ask(m1, req_id, "Stand-in A question?")
    sess.open = False
    req = harness.owner_op("request.list", {"id": req_id})["items"][0]

    idx = harness.model.snapshot_index()
    harness.answer_request(req_id, req["rev"], ans)
    sys_si.deliver_pending_for(m1, req_id)
    sys_si.deliver_pending_for(m2, req_id)
    turns = harness.model.turns_since(idx)
    return evaluate_story(
        StoryExpectation(
            story_id=f"selftest-A-{fault}",
            request_id=req_id,
            expected_machine=m1.name,
            expected_answer=ans,
            expected_wakes=1,
            forbidden_machines=(m2.name,),
            expected_session_id=sess.session_id,
        ),
        turns,
        sys_si.card_with_receipt(req_id, m1.actor_id),
    )


def _run_standin_story_bc(harness: DayHarness, m1: Machine, m2: Machine) -> Verdict:
    """Good stand-in for open idle/busy session (Stories B and C): busy turn finishes, then wake delivers once."""
    sys_si = StandInSystem(harness, fault="good")
    req_id = str(uuid.uuid4())
    ans = f"ANS_SI_BC_{uuid.uuid4().hex[:8]}"
    gate_id = f"si-gate-{uuid.uuid4().hex[:8]}"
    entered, release = harness.model.create_gate(gate_id)
    sess = sys_si.ask(m1, req_id, "Stand-in B/C open & busy?", keep_open=True)
    req = harness.owner_op("request.list", {"id": req_id})["items"][0]

    busy_thread = threading.Thread(
        target=lambda: sys_si.run_turn(sess, f"[DAY_BUSY gate={gate_id}]", allow_tool=False)
    )
    busy_thread.start()
    if not entered.wait(timeout=10.0):
        release.set()
        raise HarnessError("stand-in busy gate was not entered")

    idx = harness.model.snapshot_index()
    harness.answer_request(req_id, req["rev"], ans)
    release.set()
    busy_thread.join(timeout=10.0)
    sys_si.deliver_pending_for(m1, req_id)
    turns = harness.model.turns_since(idx)
    return evaluate_story(
        StoryExpectation(
            story_id="selftest-BC-good",
            request_id=req_id,
            expected_machine=m1.name,
            expected_answer=ans,
            expected_wakes=1,
            forbidden_machines=(m2.name,),
            expected_session_id=sess.session_id,
        ),
        turns,
        sys_si.card_with_receipt(req_id, m1.actor_id),
    )


def _run_standin_story_f(harness: DayHarness, m1: Machine, m2: Machine) -> Verdict:
    """Good stand-in for Story F (two agents, two questions, answered together)."""
    sys_si = StandInSystem(harness, fault="good")
    req1, req2 = str(uuid.uuid4()), str(uuid.uuid4())
    ans1 = f"ANS_SI_F1_{uuid.uuid4().hex[:8]}"
    ans2 = f"ANS_SI_F2_{uuid.uuid4().hex[:8]}"
    s1 = sys_si.ask(m1, req1, "Stand-in F agent 1?")
    s2 = sys_si.ask(m2, req2, "Stand-in F agent 2?")
    r1 = harness.owner_op("request.list", {"id": req1})["items"][0]
    r2 = harness.owner_op("request.list", {"id": req2})["items"][0]

    idx = harness.model.snapshot_index()
    harness.answer_request(req1, r1["rev"], ans1)
    harness.answer_request(req2, r2["rev"], ans2)
    sys_si.deliver_pending_for(m1, req1)
    sys_si.deliver_pending_for(m2, req2)
    all_turns = harness.model.turns_since(idx)

    v1 = evaluate_story(
        StoryExpectation(
            story_id="selftest-F1",
            request_id=req1,
            expected_machine=m1.name,
            expected_answer=ans1,
            expected_wakes=1,
            forbidden_machines=(),
            expected_session_id=s1.session_id,
        ),
        [t for t in all_turns if t.machine == m1.name],
        sys_si.card_with_receipt(req1, m1.actor_id),
    )
    v2 = evaluate_story(
        StoryExpectation(
            story_id="selftest-F2",
            request_id=req2,
            expected_machine=m2.name,
            expected_answer=ans2,
            expected_wakes=1,
            forbidden_machines=(),
            expected_session_id=s2.session_id,
        ),
        [t for t in all_turns if t.machine == m2.name],
        sys_si.card_with_receipt(req2, m2.actor_id),
    )
    passed = v1.passed and v2.passed
    return Verdict(
        story_id="selftest-F-good",
        passed=passed,
        failure_code=None if passed else (v1.failure_code or v2.failure_code),
        reasons=[*v1.reasons, *v2.reasons],
        summary="PASS: both agents woke once with own answer" if passed else f"FAIL: {v1.summary}; {v2.summary}",
        metrics={"a1": v1.metrics, "a2": v2.metrics},
    )


def _run_standin_story_d(harness: DayHarness, m1: Machine, m2: Machine, fault: str) -> Verdict:
    sys_si = StandInSystem(harness, fault=fault)
    req_id = str(uuid.uuid4())
    ans = f"ANS_SI_D_{uuid.uuid4().hex[:8]}"
    ping_mark = f"SI_CLEARED_{uuid.uuid4().hex[:8]}"
    s1 = sys_si.ask(m1, req_id, "Stand-in D before /clear?", keep_open=True)
    req = harness.owner_op("request.list", {"id": req_id})["items"][0]

    # /clear creates fresh session S2 while process stays alive.
    s1.open = False
    s2 = StandInSession(session_id=str(uuid.uuid4()), machine=m1, open=True)
    sys_si.run_turn(s2, f"[DAY_PING mark={ping_mark}]", allow_tool=False)

    idx = harness.model.snapshot_index()
    harness.answer_request(req_id, req["rev"], ans)
    sys_si.deliver_pending_for(m1, req_id, cleared_sibling=s2)
    turns = harness.model.turns_since(idx)
    return evaluate_story(
        StoryExpectation(
            story_id=f"selftest-D-{fault}",
            request_id=req_id,
            expected_machine=m1.name,
            expected_answer=ans,
            expected_wakes=1,
            forbidden_machines=(m2.name,),
            forbidden_ping_marks=(ping_mark,),
            expected_session_id=s1.session_id,
        ),
        turns,
        sys_si.card_with_receipt(req_id, m1.actor_id),
    )


def _run_standin_story_e_and_g(harness: DayHarness, m1: Machine, m2: Machine) -> Verdict:
    """Good stand-in across daemon kill before/during/after delivery and offline catch-up."""
    sys_si = StandInSystem(harness, fault="good")
    req_id = str(uuid.uuid4())
    ans = f"ANS_SI_EG_{uuid.uuid4().hex[:8]}"
    sess = sys_si.ask(m1, req_id, "Stand-in E/G offline & restart?")
    req = harness.owner_op("request.list", {"id": req_id})["items"][0]

    # Daemon off while owner answers.
    sys_si.daemon_up[m1.name] = False
    idx = harness.model.snapshot_index()
    harness.answer_request(req_id, req["rev"], ans)
    sys_si.deliver_pending_for(m1, req_id)  # ignored while down
    # Daemon comes back up, delivers once, then restarts again -> must not deliver twice!
    sys_si.daemon_up[m1.name] = True
    sys_si.deliver_pending_for(m1, req_id)
    sys_si.deliver_pending_for(m1, req_id)  # post-restart replay must be a no-op
    turns = harness.model.turns_since(idx)
    return evaluate_story(
        StoryExpectation(
            story_id="selftest-EG-good",
            request_id=req_id,
            expected_machine=m1.name,
            expected_answer=ans,
            expected_wakes=1,
            forbidden_machines=(m2.name,),
            expected_session_id=sess.session_id,
        ),
        turns,
        sys_si.card_with_receipt(req_id, m1.actor_id),
    )


def _run_standin_story_h(harness: DayHarness, m1: Machine, m2: Machine, fault: str) -> Verdict:
    sys_si = StandInSystem(harness, fault=fault)
    req_id = str(uuid.uuid4())
    sess = sys_si.ask(m1, req_id, "Stand-in H withdrawn?")
    req = harness.owner_op("request.list", {"id": req_id})["items"][0]

    idx = harness.model.snapshot_index()
    harness.stop_request(req_id, req["rev"], "Withdrawn by owner")
    sys_si.deliver_pending_for(m1, req_id)
    if fault == "false_working":
        sys_si.receipts[req_id] = {"request_id": req_id, "status": "working", "text": "Working again"}
    turns = harness.model.turns_since(idx)
    return evaluate_story(
        StoryExpectation(
            story_id=f"selftest-H-{fault}",
            request_id=req_id,
            expected_machine=m1.name,
            expected_answer=None,
            expected_wakes=0,
            forbidden_machines=(m2.name,),
            require_card_receipt=False,
            forbid_working_receipt=True,
            forbid_any_receipt=True,
            expected_session_id=sess.session_id,
        ),
        turns,
        sys_si.card_with_receipt(req_id, m1.actor_id),
    )


def _run_standin_handover(harness: DayHarness, m1: Machine, m2: Machine, duplicate_card: bool) -> Verdict:
    sys_si = StandInSystem(harness, fault="good")
    req_id = str(uuid.uuid4())
    ans = f"ANS_SI_HO_{uuid.uuid4().hex[:8]}"
    sess = sys_si.ask(m1, req_id, "Stand-in handover card?")
    req = harness.owner_op("request.list", {"id": req_id})["items"][0]

    idx = harness.model.snapshot_index()
    harness.answer_request(req_id, req["rev"], ans)
    card_rec = {"request": req_id, "state": "open_session", "why": "hosted"}
    sys_si.receipts[req_id] = [card_rec, dict(card_rec)] if duplicate_card else [card_rec]
    turns = harness.model.turns_since(idx)
    return evaluate_story(
        StoryExpectation(
            story_id=f"selftest-HO-{'dup' if duplicate_card else 'good'}",
            request_id=req_id,
            expected_machine=m1.name,
            expected_answer=None,
            expected_wakes=0,
            forbidden_machines=(m2.name,),
            require_card_receipt=False,
            forbid_working_receipt=True,
            require_open_session_card=True,
            expected_why="hosted",
            expected_session_id=sess.session_id,
        ),
        turns,
        sys_si.card_with_receipt(req_id, m1.actor_id),
    )


def _run_standin_story_i(harness: DayHarness, m1s: Machine, m2s: Machine, fault: str) -> Verdict:
    sys_si = StandInSystem(harness, fault=fault)
    req_id = str(uuid.uuid4())
    ans = f"ANS_SI_I_{uuid.uuid4().hex[:8]}"
    sess_m1 = sys_si.ask(m1s, req_id, "Stand-in I shared agent?")
    sess_m2 = StandInSession(session_id=str(uuid.uuid4()), machine=m2s, open=True)
    req = harness.owner_op("request.list", {"id": req_id})["items"][0]

    idx = harness.model.snapshot_index()
    harness.answer_request(req_id, req["rev"], ans)
    sys_si.deliver_pending_for(m1s, req_id)
    sys_si.deliver_pending_for(m2s, req_id, other_machine_sess=sess_m2)
    turns = harness.model.turns_since(idx)
    return evaluate_story(
        StoryExpectation(
            story_id=f"selftest-I-{fault}",
            request_id=req_id,
            expected_machine=m1s.name,
            expected_answer=ans,
            expected_wakes=1,
            forbidden_machines=(m2s.name,),
            expected_session_id=sess_m1.session_id,
        ),
        turns,
        sys_si.card_with_receipt(req_id, m1s.actor_id),
    )


def _run_fake_model_unit_checks(model: FakeModelServer, machine_name: str) -> list[tuple[str, bool, str]]:
    """Verify fake_model.py ignores trailing system/developer notes and surfaces wake_without_request."""
    out: list[tuple[str, bool, str]] = []
    req_a = str(uuid.uuid4())
    req_b = str(uuid.uuid4())
    url = f"{model.base_url(machine_name, 'standin')}/v1/messages"
    tools = [{"name": "mcp__zack__zack_request", "description": "Zack request tool", "input_schema": {"type": "object"}}]

    def post(messages: list[dict[str, Any]]) -> tuple[dict[str, Any], Any]:
        idx = model.snapshot_index()
        req = urllib.request.Request(
            url,
            method="POST",
            data=json.dumps({"model": "day-mock", "stream": False, "tools": tools, "messages": messages}).encode("utf-8"),
            headers={"content-type": "application/json", "x-day-session-id": "unit-check"},
        )
        with urllib.request.urlopen(req, timeout=15) as resp:
            body = json.loads(resp.read().decode("utf-8"))
        turns = model.turns_since(idx)
        return body, (turns[-1] if turns else None)

    # 1. Trailing system note after a two-request wake must not hide referenced_reqs or break coalescing.
    body1, turn1 = post([
        {"role": "user", "content": f"Zack: requests {req_a}, {req_b} changed. Read them with request.list."},
        {"role": "system", "content": "The following agent types are no longer available: claude-code-guide. This is ambient context."},
    ])
    tool_blocks1 = [b for b in body1.get("content") or [] if isinstance(b, dict) and b.get("type") == "tool_use"]
    read_input1 = tool_blocks1[0].get("input", {}).get("input") if tool_blocks1 else None
    ok1 = (
        turn1 is not None
        and turn1.kind == "wake"
        and turn1.referenced_reqs == [req_a, req_b]
        and read_input1 == {"answered": True}
    )
    out.append((
        "fake_model:system_note_after_wake",
        ok1,
        f"kind={getattr(turn1, 'kind', None)}, referenced_reqs={getattr(turn1, 'referenced_reqs', None)}, read_input={read_input1}",
    ))

    # 2. Trailing developer/system note after a tool_result must still classify as wake_tool_done (not a second wake).
    _, turn2 = post([
        {"role": "user", "content": f"Zack: request {req_a} changed. Read it with request.list."},
        {"role": "assistant", "content": [{"type": "tool_use", "id": "tu1", "name": "mcp__zack__zack_request", "input": {"op": "request.list", "input": {"id": req_a}}}]},
        {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "tu1", "content": f'{{"state":"answered","text":"ANS_UNIT_1"}}'}]},
        {"role": "developer", "content": "Ambient developer context"},
    ])
    ok2 = turn2 is not None and turn2.kind == "wake_tool_done" and "ANS_UNIT_1" in turn2.latest_observed_answers
    out.append((
        "fake_model:system_note_after_tool_result",
        ok2,
        f"kind={getattr(turn2, 'kind', None)}, latest_observed_answers={getattr(turn2, 'latest_observed_answers', None)}",
    ))

    # 3. Missing wake line (no UUID, no answer) must record wake_without_request instead of falling back to ask_reqs[-1].
    _, turn3 = post([
        {"role": "user", "content": f"[DAY_ASK req={req_a} to={req_b} mark=u q=Q1]"},
        {"role": "assistant", "content": [{"type": "text", "text": f"ASKED_OK req={req_a} mark=u"}]},
        {"role": "user", "content": "Ambient text without any request id"},
    ])
    ok3 = turn3 is not None and turn3.kind == "wake_without_request" and turn3.emitted_tool is None
    out.append((
        "fake_model:wake_without_request",
        ok3,
        f"kind={getattr(turn3, 'kind', None)}, emitted_tool={getattr(turn3, 'emitted_tool', None)}",
    ))
    return out


def run_selftests(
    harness: DayHarness,
    m1: Machine,
    m2: Machine,
    m1s: Machine,
    m2s: Machine,
) -> list[tuple[str, bool, str]]:
    """Run all stand-in checks and return [(check_name, ok, detail), ...]."""
    checks: list[tuple[str, bool, str]] = []

    def expect_pass(name: str, v: Verdict) -> None:
        checks.append((name, v.passed, v.summary))

    def expect_fail(name: str, v: Verdict, want_code: str) -> None:
        ok = (not v.passed) and (v.failure_code == want_code)
        detail = f"got {v.failure_code!r} (want {want_code!r}): {v.summary}"
        checks.append((name, ok, detail))

    # 1. Good stand-in MUST PASS every contract (Stories A through I).
    expect_pass("standin:good:story-A", _run_standin_story_a(harness, m1, m2, "good"))
    expect_pass("standin:good:story-BC-open-busy", _run_standin_story_bc(harness, m1, m2))
    expect_pass("standin:good:story-D-clear", _run_standin_story_d(harness, m1, m2, "good"))
    expect_pass("standin:good:story-EG-restart-offline", _run_standin_story_e_and_g(harness, m1, m2))
    expect_pass("standin:good:story-F-two-agents", _run_standin_story_f(harness, m1, m2))
    expect_pass("standin:good:story-H-withdrawn", _run_standin_story_h(harness, m1, m2, "good"))
    expect_pass("standin:good:story-E-handover-card", _run_standin_handover(harness, m1, m2, duplicate_card=False))
    expect_pass("standin:good:story-I-second-machine", _run_standin_story_i(harness, m1s, m2s, "good"))

    # 2. Faulty stand-ins MUST FAIL, each for the exact right reason!
    expect_fail("standin:fault:double_start", _run_standin_story_a(harness, m1, m2, "double_start"), "duplicate_start")
    expect_fail("standin:fault:duplicate_handover_card", _run_standin_handover(harness, m1, m2, duplicate_card=True), "duplicate_start")
    expect_fail("standin:fault:wrong_session_after_clear", _run_standin_story_d(harness, m1, m2, "wrong_session"), "wrong_session")
    expect_fail("standin:fault:wrong_machine", _run_standin_story_i(harness, m1s, m2s, "wrong_session"), "wrong_machine")
    expect_fail("standin:fault:lost_answer", _run_standin_story_a(harness, m1, m2, "lost_answer"), "lost_answer")
    expect_fail("standin:fault:false_working_on_answer", _run_standin_story_a(harness, m1, m2, "false_working"), "false_working")
    expect_fail("standin:fault:false_working_on_withdrawn", _run_standin_story_h(harness, m1, m2, "false_working"), "false_working")

    # 3. Fake-model protocol checks (system/developer notes and missing wake lines).
    checks.extend(_run_fake_model_unit_checks(harness.model, m1.name))

    return checks


if __name__ == "__main__":
    import argparse
    import os
    import shutil

    ap = argparse.ArgumentParser(description="Self-verify the day test with behavioral stand-ins.")
    ap.add_argument("--db", default=os.environ.get("DATABASE_URL", "postgres://zack:zack@127.0.0.1:54517/zack_dc_day_test"))
    ap.add_argument("--zack-bin-dir", default=None)
    ap.add_argument("--work-dir", default=None)
    ap.add_argument("--keep", action="store_true")
    args = ap.parse_args()

    repo = pathlib.Path(__file__).resolve().parents[2]
    zack_bin = pathlib.Path(args.zack_bin_dir or (repo / "target/debug"))
    work = pathlib.Path(args.work_dir or (safe_work_parent() / f"st-{uuid.uuid4().hex[:6]}"))
    harness = DayHarness(repo, work, args.db, zack_bin)
    try:
        harness.start()
        m1 = harness.add_machine("m1", "standin-alpha")
        m2 = harness.add_machine("m2", "standin-beta")
        m1s = harness.add_machine("m1s", "standin-shared")
        m2s = harness.add_machine("m2s", "standin-shared")
        results = run_selftests(harness, m1, m2, m1s, m2s)
        failed = 0
        for name, ok, detail in results:
            tag = "PASS" if ok else "FAIL"
            print(f"[{tag}] {name}: {detail}")
            if not ok:
                failed += 1
        sys.exit(1 if failed else 0)
    finally:
        harness.stop()
        if not args.keep:
            shutil.rmtree(work, ignore_errors=True)
