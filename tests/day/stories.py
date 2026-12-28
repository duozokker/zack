#!/usr/bin/env python3
"""Stories A through I for the Zack black-box day test.

Each story exercises real zack-server + Postgres + real client binaries (Claude
Code, Codex, OpenCode) against our localhost FakeModelServer and evaluates
strictly from black-box observations via harness.evaluate_story().
"""
from __future__ import annotations

import json
import threading
import time
import uuid
from typing import Any, Callable

from clients import (
    ClaudeInteractiveSession,
    OpenCodeServer,
    ask_in_claude_session,
    make_ask_prompt,
    make_busy_prompt,
    make_ping_prompt,
    read_in_claude_session,
    run_claude_once,
    run_claude_terminal_and_close,
    run_codex_once,
)
from fake_model import TurnRecord
from harness import (
    DayHarness,
    HarnessError,
    Machine,
    StoryExpectation,
    Verdict,
    evaluate_story,
)


def _wait_for_pending_request(harness: DayHarness, req_id: str, timeout: float = 15.0) -> dict[str, Any]:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        res = harness.owner_op("request.list", {"id": req_id})
        items = res.get("items") or []
        if items:
            return items[0]
        time.sleep(0.15)
    raise HarnessError(
        f"Agent did not create request {req_id} in zack-server within {timeout:.1f}s "
        "(check client MCP config and fake model tool call)."
    )


def _wait_for_wake_and_settle(
    harness: DayHarness,
    since_index: int,
    expected_wakes: int,
    wake_timeout: float,
    settle_seconds: float,
    want_answer: str | None = None,
) -> list[TurnRecord]:
    """Wait until expected wakes (and optional answer read) finish, then wait settle_seconds
    extra to catch any delayed duplicate second start."""
    if expected_wakes > 0:
        def ready(turns: list[TurnRecord]) -> bool:
            wakes = [t for t in turns if t.kind == "wake"]
            if len(wakes) < expected_wakes:
                return False
            if want_answer is None:
                return True
            followups = [t for t in turns if t.kind in ("wake", "wake_tool_done")]
            seen = {a for t in followups for a in t.observed_answers}
            return want_answer in seen

        harness.model.wait_for(ready, since_index=since_index, timeout=wake_timeout)
    turns = harness.model.turns_since(since_index)
    if settle_seconds > 0 and (expected_wakes == 0 or any(t.kind == "wake" for t in turns)):
        time.sleep(settle_seconds)
        turns = harness.model.turns_since(since_index)
    return turns


def _inspect_card_after_wake(
    harness: DayHarness, req_id: str, actor_id: str, turns: list[TurnRecord], wait_receipt: float = 5.0
):
    """Inspect card/sync state; if a wake occurred, allow brief time for async session.beat receipt."""
    woke = any(t.kind == "wake" for t in turns)
    snap = harness.inspect_card(req_id, actor_id)
    if woke and not snap.has_any_receipt and wait_receipt > 0:
        deadline = time.monotonic() + wait_receipt
        while time.monotonic() < deadline:
            time.sleep(0.25)
            snap = harness.inspect_card(req_id, actor_id)
            if snap.has_any_receipt:
                break
    return snap


# ---- Story A: session ends before answer (Claude Code, Codex, OpenCode) ----

def story_a_claude(harness: DayHarness, m1: Machine, m2: Machine, wake_timeout: float, settle: float) -> Verdict:
    req_id = str(uuid.uuid4())
    ans = f"ANS_A_CLAUDE_{uuid.uuid4().hex[:8]}"
    prompt = make_ask_prompt(req_id, harness.owner_id, "A-claude", "Ship release candidate today?")
    sid = run_claude_terminal_and_close(m1, harness.model, prompt, req_id)
    req = _wait_for_pending_request(harness, req_id)

    idx = harness.model.snapshot_index()
    harness.answer_request(req_id, req["rev"], ans)
    turns = _wait_for_wake_and_settle(harness, idx, 1, wake_timeout, settle, want_answer=ans)
    card = _inspect_card_after_wake(harness, req_id, m1.actor_id, turns)
    return evaluate_story(
        StoryExpectation(
            story_id="A-claude",
            request_id=req_id,
            expected_machine=m1.name,
            expected_answer=ans,
            expected_wakes=1,
            forbidden_machines=(m2.name,),
            expected_session_id=sid,
        ),
        turns,
        card,
    )


def story_a_hosted(harness: DayHarness, m1: Machine, m2: Machine, wake_timeout: float, settle: float) -> Verdict:
    """Hosted/SDK runner (`claude -p`, CLAUDE_CODE_ENTRYPOINT=sdk-cli) must never be resumed behind its host."""
    req_id = str(uuid.uuid4())
    ans = f"ANS_A_HOSTED_{uuid.uuid4().hex[:8]}"
    prompt = make_ask_prompt(req_id, harness.owner_id, "A-hosted", "Hosted runner question?")
    sid, rc, out = run_claude_once(m1, prompt)
    if rc != 0:
        raise HarnessError(f"A-hosted claude -p exited {rc}:\n{out[-1200:]}")
    req = _wait_for_pending_request(harness, req_id)

    idx = harness.model.snapshot_index()
    harness.answer_request(req_id, req["rev"], ans)
    deadline = time.monotonic() + max(wake_timeout, 8.0)
    card = harness.inspect_card(req_id, m1.actor_id)
    while not card.receipts_for_req and time.monotonic() < deadline:
        time.sleep(0.25)
        card = harness.inspect_card(req_id, m1.actor_id)
    time.sleep(max(settle, 2.5))
    turns = harness.model.turns_since(idx)
    card = harness.inspect_card(req_id, m1.actor_id)
    return evaluate_story(
        StoryExpectation(
            story_id="A-hosted",
            request_id=req_id,
            expected_machine=m1.name,
            expected_answer=None,
            expected_wakes=0,
            forbidden_machines=(m2.name,),
            require_card_receipt=False,
            forbid_working_receipt=True,
            require_open_session_card=True,
            expected_why="hosted",
            expected_session_id=sid,
        ),
        turns,
        card,
    )


def story_a_codex(harness: DayHarness, m1: Machine, m2: Machine, wake_timeout: float, settle: float) -> Verdict:
    req_id = str(uuid.uuid4())
    ans = f"ANS_A_CODEX_{uuid.uuid4().hex[:8]}"
    prompt = make_ask_prompt(req_id, harness.owner_id, "A-codex", "Enable new checkout flag?")
    sid, rc, out = run_codex_once(m1, prompt)
    if rc != 0:
        raise HarnessError(f"A-codex initial codex exec exited {rc}:\n{out[-1200:]}")
    req = _wait_for_pending_request(harness, req_id)

    idx = harness.model.snapshot_index()
    harness.answer_request(req_id, req["rev"], ans)
    turns = _wait_for_wake_and_settle(harness, idx, 1, wake_timeout, settle, want_answer=ans)
    card = _inspect_card_after_wake(harness, req_id, m1.actor_id, turns)
    return evaluate_story(
        StoryExpectation(
            story_id="A-codex",
            request_id=req_id,
            expected_machine=m1.name,
            expected_answer=ans,
            expected_wakes=1,
            forbidden_machines=(m2.name,),
            expected_session_id=sid,
        ),
        turns,
        card,
    )


def story_a_opencode(harness: DayHarness, m1: Machine, m2: Machine, wake_timeout: float, settle: float) -> Verdict:
    req_id = str(uuid.uuid4())
    ans = f"ANS_A_OPENCODE_{uuid.uuid4().hex[:8]}"
    oc = OpenCodeServer(m1)
    oc.start()
    try:
        sid = oc.create_session()
        before = harness.model.snapshot_index()
        oc.prompt(sid, make_ask_prompt(req_id, harness.owner_id, "A-opencode", "Deploy migrations now?"))
        harness.model.wait_for(
            lambda ts: any(t.kind == "ask_done" and req_id in t.ask_reqs_in_history for t in ts),
            since_index=before,
            timeout=25.0,
        )
        req = _wait_for_pending_request(harness, req_id)
    finally:
        # Session ends before the owner answers.
        oc.stop()

    idx = harness.model.snapshot_index()
    harness.answer_request(req_id, req["rev"], ans)
    turns = _wait_for_wake_and_settle(harness, idx, 1, wake_timeout, settle, want_answer=ans)
    card = _inspect_card_after_wake(harness, req_id, m1.actor_id, turns)
    return evaluate_story(
        StoryExpectation(
            story_id="A-opencode",
            request_id=req_id,
            expected_machine=m1.name,
            expected_answer=ans,
            expected_wakes=1,
            forbidden_machines=(m2.name,),
        ),
        turns,
        card,
    )


# ---- Story B: session is still open and idle ----

def story_b_claude(harness: DayHarness, m1: Machine, m2: Machine, wake_timeout: float, settle: float) -> Verdict:
    req_id = str(uuid.uuid4())
    ans = f"ANS_B_CLAUDE_{uuid.uuid4().hex[:8]}"
    sess = ClaudeInteractiveSession(m1, harness.model)
    sess.start()
    try:
        before = harness.model.snapshot_index()
        sess.send_line(make_ask_prompt(req_id, harness.owner_id, "B-claude", "Keep old API alias?"))
        turns_ask = harness.model.wait_for(
            lambda ts: any(t.kind == "ask_done" and req_id in t.ask_reqs_in_history for t in ts),
            since_index=before,
            timeout=30.0,
        )
        req = _wait_for_pending_request(harness, req_id)
        if not sess.alive():
            raise HarnessError(f"B-claude PTY exited prematurely:\n{sess.tail_text()}")
        ask_sid = next((t.session_header for t in turns_ask if t.session_header), None)

        idx = harness.model.snapshot_index()
        harness.answer_request(req_id, req["rev"], ans)
        turns = _wait_for_wake_and_settle(harness, idx, 1, wake_timeout, settle, want_answer=ans)
        card = harness.inspect_card(req_id, m1.actor_id)
        return evaluate_story(
            StoryExpectation(
                story_id="B-claude",
                request_id=req_id,
                expected_machine=m1.name,
                expected_answer=ans,
                expected_wakes=1,
                forbidden_machines=(m2.name,),
                expected_session_id=ask_sid,
            ),
            turns,
            card,
        )
    finally:
        sess.close()


def story_b_opencode(harness: DayHarness, m1: Machine, m2: Machine, wake_timeout: float, settle: float) -> Verdict:
    req_id = str(uuid.uuid4())
    ans = f"ANS_B_OPENCODE_{uuid.uuid4().hex[:8]}"
    oc = OpenCodeServer(m1)
    oc.start()
    try:
        sid = oc.create_session()
        before = harness.model.snapshot_index()
        oc.prompt(sid, make_ask_prompt(req_id, harness.owner_id, "B-opencode", "Use blue banner?"))
        harness.model.wait_for(
            lambda ts: any(t.kind == "ask_done" and req_id in t.ask_reqs_in_history for t in ts),
            since_index=before,
            timeout=25.0,
        )
        req = _wait_for_pending_request(harness, req_id)

        # Keep opencode serve running and session open & idle while owner answers.
        idx = harness.model.snapshot_index()
        harness.answer_request(req_id, req["rev"], ans)
        turns = _wait_for_wake_and_settle(harness, idx, 1, wake_timeout, settle, want_answer=ans)
        card = _inspect_card_after_wake(harness, req_id, m1.actor_id, turns)
        return evaluate_story(
            StoryExpectation(
                story_id="B-opencode",
                request_id=req_id,
                expected_machine=m1.name,
                expected_answer=ans,
                expected_wakes=1,
                forbidden_machines=(m2.name,),
            ),
            turns,
            card,
        )
    finally:
        oc.stop()


# ---- Story C: session is open and busy ----

def story_c_claude(harness: DayHarness, m1: Machine, m2: Machine, wake_timeout: float, settle: float) -> Verdict:
    req_id = str(uuid.uuid4())
    ans = f"ANS_C_CLAUDE_{uuid.uuid4().hex[:8]}"
    gate_id = f"gate-c-{uuid.uuid4().hex[:8]}"
    entered, release = harness.model.create_gate(gate_id)
    sess = ClaudeInteractiveSession(m1, harness.model)
    sess.start()
    try:
        before = harness.model.snapshot_index()
        sess.send_line(make_ask_prompt(req_id, harness.owner_id, "C-claude", "Pause backfill job?"))
        turns_ask = harness.model.wait_for(
            lambda ts: any(t.kind == "ask_done" and req_id in t.ask_reqs_in_history for t in ts),
            since_index=before,
            timeout=30.0,
        )
        req = _wait_for_pending_request(harness, req_id)
        ask_sid = next((t.session_header for t in turns_ask if t.session_header), None)

        # Make the open session genuinely busy mid-turn at the fake model.
        sess.send_line(make_busy_prompt(gate_id))
        if not entered.wait(timeout=15.0):
            raise HarnessError(f"C-claude busy turn did not reach fake model:\n{sess.tail_text()}")

        idx = harness.model.snapshot_index()
        # Answer WHILE the session is actively busy.
        harness.answer_request(req_id, req["rev"], ans)
        time.sleep(2.0)
        release.set()

        turns = _wait_for_wake_and_settle(harness, idx, 1, wake_timeout, settle, want_answer=ans)
        card = harness.inspect_card(req_id, m1.actor_id)
        return evaluate_story(
            StoryExpectation(
                story_id="C-claude",
                request_id=req_id,
                expected_machine=m1.name,
                expected_answer=ans,
                expected_wakes=1,
                forbidden_machines=(m2.name,),
                expected_session_id=ask_sid,
            ),
            turns,
            card,
        )
    finally:
        release.set()
        sess.close()


# ---- Story D: after /clear, old session id is stale ----

def story_d_claude(harness: DayHarness, m1: Machine, m2: Machine, wake_timeout: float, settle: float) -> Verdict:
    req_id = str(uuid.uuid4())
    ans = f"ANS_D_CLAUDE_{uuid.uuid4().hex[:8]}"
    ping_mark = f"CLEARED_S2_{uuid.uuid4().hex[:8]}"
    sess = ClaudeInteractiveSession(m1, harness.model)
    sess.start()
    try:
        before = harness.model.snapshot_index()
        sess.send_line(make_ask_prompt(req_id, harness.owner_id, "D-claude-S1", "Rename billing table?"))
        turns_ask = harness.model.wait_for(
            lambda ts: any(t.kind == "ask_done" and req_id in t.ask_reqs_in_history for t in ts),
            since_index=before,
            timeout=30.0,
        )
        req = _wait_for_pending_request(harness, req_id)
        ask_sid = next((t.session_header for t in turns_ask if t.session_header), None)

        # User runs /clear in the same terminal -> MCP process keeps stale env session id,
        # while the live terminal moves to a brand new session S2!
        sess.send_clear()
        ping_idx = harness.model.snapshot_index()
        sess.send_line(make_ping_prompt(ping_mark))
        ping_turns = harness.model.wait_for(
            lambda ts: any(t.kind == "ping" and ping_mark in t.ping_marks_in_history for t in ts),
            since_index=ping_idx,
            timeout=20.0,
        )
        if not any(t.kind == "ping" and ping_mark in t.ping_marks_in_history for t in ping_turns):
            raise HarnessError(f"D-claude post-/clear ping did not reach fake model:\n{sess.tail_text()}")

        # Now answer the old S1 question. S2 MUST NEVER receive it; S1 must resume cleanly once.
        idx = harness.model.snapshot_index()
        harness.answer_request(req_id, req["rev"], ans)
        turns = _wait_for_wake_and_settle(harness, idx, 1, wake_timeout, settle, want_answer=ans)
        card = _inspect_card_after_wake(harness, req_id, m1.actor_id, turns)
        return evaluate_story(
            StoryExpectation(
                story_id="D-claude",
                request_id=req_id,
                expected_machine=m1.name,
                expected_answer=ans,
                expected_wakes=1,
                forbidden_machines=(m2.name,),
                forbidden_ping_marks=(ping_mark,),
                require_ask_history=True,
                expected_session_id=ask_sid,
            ),
            turns,
            card,
        )
    finally:
        sess.close()


# ---- Story E: daemon killed before, during, and after delivery ----

def story_e_before(harness: DayHarness, m1: Machine, m2: Machine, wake_timeout: float, settle: float) -> Verdict:
    req_id = str(uuid.uuid4())
    ans = f"ANS_E_BEFORE_{uuid.uuid4().hex[:8]}"
    sid = run_claude_terminal_and_close(
        m1, harness.model, make_ask_prompt(req_id, harness.owner_id, "E-before", "Rotate staging key?"), req_id
    )
    req = _wait_for_pending_request(harness, req_id)

    # Kill daemon BEFORE owner answers.
    harness.kill_daemon(m1)
    idx = harness.model.snapshot_index()
    harness.answer_request(req_id, req["rev"], ans)
    time.sleep(0.8)
    harness.start_daemon(m1)

    turns = _wait_for_wake_and_settle(harness, idx, 1, wake_timeout, settle, want_answer=ans)
    card = _inspect_card_after_wake(harness, req_id, m1.actor_id, turns)
    return evaluate_story(
        StoryExpectation(
            story_id="E-before",
            request_id=req_id,
            expected_machine=m1.name,
            expected_answer=ans,
            expected_wakes=1,
            forbidden_machines=(m2.name,),
            expected_session_id=sid,
        ),
        turns,
        card,
    )


def story_e_during(harness: DayHarness, m1: Machine, m2: Machine, wake_timeout: float, settle: float) -> Verdict:
    req_id = str(uuid.uuid4())
    ans = f"ANS_E_DURING_{uuid.uuid4().hex[:8]}"
    sid = run_claude_terminal_and_close(
        m1, harness.model, make_ask_prompt(req_id, harness.owner_id, "E-during", "Run cache warm-up?"), req_id
    )
    req = _wait_for_pending_request(harness, req_id)

    killed = threading.Event()

    def kill_on_wake(_rec: TurnRecord) -> None:
        if killed.is_set():
            return
        killed.set()
        harness.kill_daemon(m1)
        threading.Timer(0.5, lambda: harness.start_daemon(m1)).start()

    harness.model.add_on_wake(kill_on_wake)
    try:
        idx = harness.model.snapshot_index()
        harness.answer_request(req_id, req["rev"], ans)
        # If daemon did not wake within 1.5s, also force a kill+restart mid-window to test survival.
        turns = _wait_for_wake_and_settle(harness, idx, 1, wake_timeout, settle, want_answer=ans)
        if not killed.is_set():
            harness.kill_daemon(m1)
            time.sleep(0.3)
            harness.start_daemon(m1)
            time.sleep(1.5)
            turns = harness.model.turns_since(idx)
    finally:
        harness.model.clear_on_wake()
        harness.start_daemon(m1)

    card = _inspect_card_after_wake(harness, req_id, m1.actor_id, turns)
    return evaluate_story(
        StoryExpectation(
            story_id="E-during",
            request_id=req_id,
            expected_machine=m1.name,
            expected_answer=ans,
            expected_wakes=1,
            forbidden_machines=(m2.name,),
            expected_session_id=sid,
        ),
        turns,
        card,
    )


def story_e_after(harness: DayHarness, m1: Machine, m2: Machine, wake_timeout: float, settle: float) -> Verdict:
    req_id = str(uuid.uuid4())
    ans = f"ANS_E_AFTER_{uuid.uuid4().hex[:8]}"
    sid = run_claude_terminal_and_close(
        m1, harness.model, make_ask_prompt(req_id, harness.owner_id, "E-after", "Archive old build?"), req_id
    )
    req = _wait_for_pending_request(harness, req_id)

    idx = harness.model.snapshot_index()
    harness.answer_request(req_id, req["rev"], ans)
    _wait_for_wake_and_settle(harness, idx, 1, wake_timeout, 1.0, want_answer=ans)

    # Kill daemon AFTER delivery, restart it, and verify no second start happens!
    harness.kill_daemon(m1)
    time.sleep(0.4)
    harness.start_daemon(m1)
    time.sleep(settle)

    turns = harness.model.turns_since(idx)
    card = _inspect_card_after_wake(harness, req_id, m1.actor_id, turns)
    return evaluate_story(
        StoryExpectation(
            story_id="E-after",
            request_id=req_id,
            expected_machine=m1.name,
            expected_answer=ans,
            expected_wakes=1,
            forbidden_machines=(m2.name,),
            expected_session_id=sid,
        ),
        turns,
        card,
    )


def story_e_handover_kill(
    harness: DayHarness, m1: Machine, m2: Machine, wake_timeout: float, settle: float
) -> Verdict:
    """SIGKILL of the listener during hand-over to the person must produce exactly one open_session card."""
    req_id = str(uuid.uuid4())
    ans = f"ANS_E_HO_{uuid.uuid4().hex[:8]}"
    prompt = make_ask_prompt(req_id, harness.owner_id, "E-handover-kill", "Hand-over kill test?")
    sid, rc, out = run_claude_once(m1, prompt)
    if rc != 0:
        raise HarnessError(f"E-handover-kill claude -p exited {rc}:\n{out[-1200:]}")
    req = _wait_for_pending_request(harness, req_id)

    idx = harness.model.snapshot_index()
    harness.answer_request(req_id, req["rev"], ans)
    # Kill the listener right during the hand-over window, before/while it writes and reports the card.
    time.sleep(0.15)
    harness.kill_daemon(m1)
    time.sleep(0.3)
    harness.start_daemon(m1)

    deadline = time.monotonic() + max(wake_timeout, 10.0)
    card = harness.inspect_card(req_id, m1.actor_id)
    while not card.receipts_for_req and time.monotonic() < deadline:
        time.sleep(0.25)
        card = harness.inspect_card(req_id, m1.actor_id)

    # Kill the listener a second time right after the card lands to prove restart never duplicates it.
    harness.kill_daemon(m1)
    time.sleep(0.3)
    harness.start_daemon(m1)
    time.sleep(max(settle, 2.5))

    turns = harness.model.turns_since(idx)
    card = harness.inspect_card(req_id, m1.actor_id)
    return evaluate_story(
        StoryExpectation(
            story_id="E-handover-kill",
            request_id=req_id,
            expected_machine=m1.name,
            expected_answer=None,
            expected_wakes=0,
            forbidden_machines=(m2.name,),
            require_card_receipt=False,
            forbid_working_receipt=True,
            require_open_session_card=True,
            expected_why="hosted",
            expected_session_id=sid,
        ),
        turns,
        card,
    )


# ---- Story F: two agents, two questions, answered together ----

def story_f_two_answers(
    harness: DayHarness, m1: Machine, m2: Machine, wake_timeout: float, settle: float
) -> Verdict:
    """One session asks two questions; both are answered at once -> each answer is read exactly once."""
    req1 = str(uuid.uuid4())
    req2 = str(uuid.uuid4())
    ans1 = f"ANS_F_TWO1_{uuid.uuid4().hex[:8]}"
    ans2 = f"ANS_F_TWO2_{uuid.uuid4().hex[:8]}"

    sess = ClaudeInteractiveSession(m1, harness.model)
    sess.start()
    try:
        sid1 = ask_in_claude_session(
            sess, harness.model, make_ask_prompt(req1, harness.owner_id, "F-two-1", "Approve chart layout?"), req1
        )
        sid2 = ask_in_claude_session(
            sess, harness.model, make_ask_prompt(req2, harness.owner_id, "F-two-2", "Approve color palette?"), req2
        )
        ask_sid = sid1 or sid2
        time.sleep(1.0)
    finally:
        sess.close()
        time.sleep(0.8)

    r1 = _wait_for_pending_request(harness, req1)
    r2 = _wait_for_pending_request(harness, req2)

    idx = harness.model.snapshot_index()
    barrier = threading.Barrier(2)
    errs: list[Exception] = []

    def answer_one(rid: str, rev: str, text: str) -> None:
        try:
            barrier.wait(timeout=5.0)
            harness.answer_request(rid, rev, text)
        except Exception as e:
            errs.append(e)

    t1 = threading.Thread(target=answer_one, args=(req1, r1["rev"], ans1))
    t2 = threading.Thread(target=answer_one, args=(req2, r2["rev"], ans2))
    t1.start(); t2.start(); t1.join(); t2.join()
    if errs:
        raise HarnessError(f"F-two-answers concurrent answers failed: {errs}")

    def both_read(ts: list[TurnRecord]) -> bool:
        seen = {a for t in ts if t.kind in ("wake", "wake_tool_done") and t.machine == m1.name for a in t.observed_answers}
        return ans1 in seen and ans2 in seen

    harness.model.wait_for(both_read, since_index=idx, timeout=max(wake_timeout, 20.0))
    time.sleep(settle)
    turns = harness.model.turns_since(idx)
    card1 = _inspect_card_after_wake(harness, req1, m1.actor_id, turns)
    card2 = _inspect_card_after_wake(harness, req2, m1.actor_id, turns)

    wakes = [t for t in turns if t.kind == "wake"]
    bad_machine = [t for t in wakes if t.machine != m1.name]
    good_wakes = [t for t in wakes if t.machine == m1.name]
    # Count how many separate tool-result reads returned each answer token.
    read_turns = [t for t in turns if t.kind == "wake_tool_done" and t.machine == m1.name]
    c1 = sum(1 for t in read_turns if ans1 in t.latest_observed_answers)
    c2 = sum(1 for t in read_turns if ans2 in t.latest_observed_answers)

    reasons: list[str] = []
    code: str | None = None

    def fail(fc: str, msg: str) -> None:
        nonlocal code
        if code is None:
            code = fc
        reasons.append(f"[{fc}] {msg}")

    if bad_machine:
        fail("wrong_machine", f"wakes arrived on wrong machine(s): {sorted({t.machine for t in bad_machine})}")
    for w in good_wakes:
        if req1 not in w.ask_reqs_in_history or req2 not in w.ask_reqs_in_history:
            fail("wrong_session", f"wake history missing asks {req1},{req2}: saw {w.ask_reqs_in_history}")
        elif ask_sid and w.session_header and w.session_header != ask_sid:
            fail("wrong_session", f"wake session {w.session_header} != asking session {ask_sid}")
    missing_wake_lines = [t for t in turns if t.kind == "wake_without_request"]
    if missing_wake_lines:
        sample = missing_wake_lines[0].latest_text[:200]
        fail("wake_without_request", f"the model did not see the wake line (latest_text={sample!r})")
    if c1 > 1 or c2 > 1:
        fail("duplicate_start", f"expected each answer read once, got reads ans1={c1}, ans2={c2} (wakes={len(good_wakes)})")
    if len(good_wakes) > 2:
        fail("duplicate_start", f"too many wakes for two simultaneous answers: {len(good_wakes)}")
    if c1 == 0 or c2 == 0:
        fail("lost_answer", f"missing answer read: ans1={c1}, ans2={c2}, wakes={len(good_wakes)}")
    if not card1.claims_working or not card2.claims_working:
        fail(
            "missing_card_receipt",
            f"expected working receipts for both requests: q1={card1.claims_working}, q2={card2.claims_working}",
        )

    passed = code is None
    metrics = {
        "wakes_total": len(wakes),
        "wakes_m1": len(good_wakes),
        "reads_ans1": c1,
        "reads_ans2": c2,
        "q1_working": card1.claims_working,
        "q2_working": card2.claims_working,
        "q1_receipts": card1.receipts_for_req,
        "q2_receipts": card2.receipts_for_req,
        "wake_details": [
            {
                "seq": t.seq,
                "kind": t.kind,
                "emitted_tool": t.emitted_tool,
                "referenced_reqs": t.referenced_reqs,
                "latest_observed_answers": t.latest_observed_answers,
                "latest_text": t.latest_text[:300],
            }
            for t in turns
            if t.kind in ("wake", "wake_tool_done", "wake_without_request")
        ],
    }
    return Verdict(
        story_id="F-two-answers",
        passed=passed,
        failure_code=code,
        reasons=reasons,
        summary=(
            f"PASS: wakes={len(good_wakes)} on {m1.name}, reads=({c1},{c2}), receipts=(True,True)"
            if passed
            else f"FAIL ({code}): " + "; ".join(reasons)
        ),
        metrics=metrics,
    )

def story_f_two_agents(harness: DayHarness, m1: Machine, m2: Machine, wake_timeout: float, settle: float) -> Verdict:
    req1 = str(uuid.uuid4())
    req2 = str(uuid.uuid4())
    ans1 = f"ANS_F_AGENT1_{uuid.uuid4().hex[:8]}"
    ans2 = f"ANS_F_AGENT2_{uuid.uuid4().hex[:8]}"

    sid1 = run_claude_terminal_and_close(
        m1, harness.model, make_ask_prompt(req1, harness.owner_id, "F-agent1", "Merge PR one?"), req1
    )
    sid2 = run_claude_terminal_and_close(
        m2, harness.model, make_ask_prompt(req2, harness.owner_id, "F-agent2", "Merge PR two?"), req2
    )

    r1 = _wait_for_pending_request(harness, req1)
    r2 = _wait_for_pending_request(harness, req2)

    idx = harness.model.snapshot_index()
    # Answer both questions simultaneously from two threads.
    barrier = threading.Barrier(2)
    errs: list[Exception] = []

    def answer_one(rid: str, rev: str, text: str) -> None:
        try:
            barrier.wait(timeout=5.0)
            harness.answer_request(rid, rev, text)
        except Exception as e:
            errs.append(e)

    t1 = threading.Thread(target=answer_one, args=(req1, r1["rev"], ans1))
    t2 = threading.Thread(target=answer_one, args=(req2, r2["rev"], ans2))
    t1.start(); t2.start(); t1.join(); t2.join()
    if errs:
        raise HarnessError(f"F concurrent answers failed: {errs}")

    # Wait until both wakes complete, then settle.
    def both_ready(turns: list[TurnRecord]) -> bool:
        m1_ans = {a for t in turns if t.machine == m1.name for a in t.observed_answers}
        m2_ans = {a for t in turns if t.machine == m2.name for a in t.observed_answers}
        return ans1 in m1_ans and ans2 in m2_ans

    harness.model.wait_for(both_ready, since_index=idx, timeout=wake_timeout)
    time.sleep(settle)
    all_turns = harness.model.turns_since(idx)

    m1_turns = [t for t in all_turns if t.machine == m1.name]
    m2_turns = [t for t in all_turns if t.machine == m2.name]

    v1 = evaluate_story(
        StoryExpectation(
            story_id="F-agent1",
            request_id=req1,
            expected_machine=m1.name,
            expected_answer=ans1,
            expected_wakes=1,
            forbidden_machines=(),
            expected_session_id=sid1,
        ),
        m1_turns,
        _inspect_card_after_wake(harness, req1, m1.actor_id, m1_turns),
    )
    v2 = evaluate_story(
        StoryExpectation(
            story_id="F-agent2",
            request_id=req2,
            expected_machine=m2.name,
            expected_answer=ans2,
            expected_wakes=1,
            forbidden_machines=(),
            expected_session_id=sid2,
        ),
        m2_turns,
        _inspect_card_after_wake(harness, req2, m2.actor_id, m2_turns),
    )

    # Check cross-contamination: agent 1 must never see ans2; agent 2 must never see ans1.
    m1_seen = {a for t in m1_turns for a in t.observed_answers}
    m2_seen = {a for t in m2_turns for a in t.observed_answers}
    reasons: list[str] = []
    code: str | None = None
    if ans2 in m1_seen or ans1 in m2_seen:
        code = "wrong_session"
        reasons.append(f"[wrong_session] cross-agent leak: m1_seen={sorted(m1_seen)}, m2_seen={sorted(m2_seen)}")
    for v in (v1, v2):
        if not v.passed:
            if code is None:
                code = v.failure_code
            reasons.extend(f"{v.story_id}: {r}" for r in v.reasons)

    passed = code is None
    return Verdict(
        story_id="F-two-agents",
        passed=passed,
        failure_code=code,
        reasons=reasons,
        summary=("PASS: both agents woke once with own answer" if passed else f"FAIL ({code}): " + "; ".join(reasons)),
        metrics={"agent1": v1.metrics, "agent2": v2.metrics},
    )


# ---- Story G: machine 1 is off, comes back later ----

def story_g_offline(harness: DayHarness, m1: Machine, m2: Machine, wake_timeout: float, settle: float) -> Verdict:
    req_id = str(uuid.uuid4())
    ans = f"ANS_G_OFFLINE_{uuid.uuid4().hex[:8]}"
    sid = run_claude_terminal_and_close(
        m1, harness.model, make_ask_prompt(req_id, harness.owner_id, "G-offline", "Keep nightly snapshot?"), req_id
    )
    req = _wait_for_pending_request(harness, req_id)

    # Machine 1 goes offline cleanly.
    harness.stop_daemon(m1, force=False)

    idx = harness.model.snapshot_index()
    harness.answer_request(req_id, req["rev"], ans)

    # Advance workspace sync_seq with unrelated activity while machine 1 is offline.
    for i in range(8):
        harness.owner_op(
            "issue.create",
            {"id": str(uuid.uuid4()), "fields": {"title": f"Offline gap activity {i}"}, "mode": "commit"},
        )
    time.sleep(1.5)

    # Machine 1 boots back up later.
    harness.start_daemon(m1)
    turns = _wait_for_wake_and_settle(harness, idx, 1, wake_timeout, settle, want_answer=ans)
    card = _inspect_card_after_wake(harness, req_id, m1.actor_id, turns)
    return evaluate_story(
        StoryExpectation(
            story_id="G-offline",
            request_id=req_id,
            expected_machine=m1.name,
            expected_answer=ans,
            expected_wakes=1,
            forbidden_machines=(m2.name,),
            expected_session_id=sid,
        ),
        turns,
        card,
    )


# ---- Story H: answer is changed or withdrawn ----

def story_h_withdrawn(harness: DayHarness, m1: Machine, m2: Machine, wake_timeout: float, settle: float) -> Verdict:
    """Owner withdraws pending question: closed Claude must NOT wake and no card receipt may appear."""
    req_id = str(uuid.uuid4())
    sid = run_claude_terminal_and_close(
        m1, harness.model, make_ask_prompt(req_id, harness.owner_id, "H-withdrawn", "Proceed with import?"), req_id
    )
    req = _wait_for_pending_request(harness, req_id)

    idx = harness.model.snapshot_index()
    harness.stop_request(req_id, req["rev"], "Withdrawn before answering")
    time.sleep(max(settle, 4.0))
    turns = harness.model.turns_since(idx)
    card = harness.inspect_card(req_id, m1.actor_id)
    verdict = evaluate_story(
        StoryExpectation(
            story_id="H-withdrawn",
            request_id=req_id,
            expected_machine=m1.name,
            expected_answer=None,
            expected_wakes=0,
            forbidden_machines=(m2.name,),
            require_card_receipt=False,
            forbid_working_receipt=True,
            forbid_any_receipt=True,
            expected_session_id=sid,
        ),
        turns,
        card,
    )
    if verdict.passed and card.request_state != "withdrawn":
        return Verdict(
            story_id="H-withdrawn",
            passed=False,
            failure_code="lost_answer",
            reasons=[f"expected request state withdrawn, got {card.request_state}"],
            summary=f"FAIL (lost_answer): state={card.request_state}",
            metrics=verdict.metrics,
        )
    return verdict


def story_h_changed(harness: DayHarness, m1: Machine, m2: Machine, wake_timeout: float, settle: float) -> Verdict:
    """Answers are final (second answer and stop refused with 409); a changed mind goes on the issue as a comment."""
    issue_id = str(uuid.uuid4())
    harness.owner_op(
        "issue.create",
        {"id": issue_id, "fields": {"title": "Deploy region decision"}, "mode": "commit"},
    )
    req_id = str(uuid.uuid4())
    ans_final = f"ANS_H_FINAL_{uuid.uuid4().hex[:8]}"
    ans_rejected = f"ANS_H_REJECTED_{uuid.uuid4().hex[:8]}"
    changed_comment = f"Changed mind: use eu-central-1 ({uuid.uuid4().hex[:8]})"

    sid = run_claude_terminal_and_close(
        m1,
        harness.model,
        make_ask_prompt(
            req_id,
            harness.owner_id,
            "H-changed",
            "Which region for deploy?",
            issue_id=issue_id,
        ),
        req_id,
    )
    req = _wait_for_pending_request(harness, req_id)

    # Pause m1 briefly while checking immutability so both 409 responses happen cleanly before wake.
    harness.stop_daemon(m1, force=False)
    idx = harness.model.snapshot_index()
    answered = harness.answer_request(req_id, req["rev"], ans_final)
    st_change, body_change = harness.owner_op_raw(
        "request.answer",
        {"id": req_id, "expected": answered["rev"], "reply": {"type": "answer", "text": ans_rejected}},
    )
    st_stop, body_stop = harness.owner_op_raw(
        "request.stop",
        {"id": req_id, "expected": answered["rev"], "reason": "Withdraw answer"},
    )
    # Record the changed mind on the linked issue as a comment.
    harness.owner_op(
        "issue.comment",
        {"id": str(uuid.uuid4()), "issue": issue_id, "body": changed_comment},
    )
    issue_after = harness.owner_op("issue.get", {"ref": f"issue:{issue_id}"})
    harness.start_daemon(m1)

    turns = _wait_for_wake_and_settle(harness, idx, 1, wake_timeout, settle, want_answer=ans_final)
    card = _inspect_card_after_wake(harness, req_id, m1.actor_id, turns)
    verdict = evaluate_story(
        StoryExpectation(
            story_id="H-changed",
            request_id=req_id,
            expected_machine=m1.name,
            expected_answer=ans_final,
            expected_wakes=1,
            forbidden_machines=(m2.name,),
            expected_session_id=sid,
        ),
        turns,
        card,
    )

    err_change = body_change.get("error", {}).get("code")
    err_stop = body_stop.get("error", {}).get("code")
    extra_reasons: list[str] = []
    if st_change != 409 or err_change != "invalid_transition":
        extra_reasons.append(f"expected second answer to fail with 409 invalid_transition, got HTTP {st_change} {err_change}")
    if st_stop != 409 or err_stop != "invalid_transition":
        extra_reasons.append(f"expected stop on answered ask to fail with 409 invalid_transition, got HTTP {st_stop} {err_stop}")
    if changed_comment not in json.dumps(issue_after):
        extra_reasons.append("changed-mind comment was not recorded on linked issue")
    if ans_rejected in (verdict.metrics.get("observed_answers") or []):
        extra_reasons.append(f"rejected second answer {ans_rejected} leaked to session")

    if extra_reasons:
        reasons = [*verdict.reasons, *extra_reasons]
        code = verdict.failure_code or "answer_change_contract"
        return Verdict(
            story_id="H-changed",
            passed=False,
            failure_code=code,
            reasons=reasons,
            summary=f"FAIL ({code}): " + "; ".join(reasons),
            metrics={
                **verdict.metrics,
                "edit_status": st_change,
                "edit_error": err_change,
                "stop_status": st_stop,
                "stop_error": err_stop,
            },
        )
    return verdict


# ---- Story I: somebody else's machine has the same agent signed in ----

def story_i_second_machine(
    harness: DayHarness,
    m1_shared: Machine,
    m2_shared: Machine,
    wake_timeout: float,
    settle: float,
) -> Verdict:
    if m1_shared.actor_id != m2_shared.actor_id:
        raise HarnessError(
            f"Story I setup error: expected same actor_id on both machines, got {m1_shared.actor_id} vs {m2_shared.actor_id}"
        )
    if m1_shared.connection_id == m2_shared.connection_id:
        raise HarnessError("Story I setup error: expected distinct connection_ids on the two machines")

    req_id = str(uuid.uuid4())
    ans = f"ANS_I_SHARED_{uuid.uuid4().hex[:8]}"

    # Keep a live idle Claude session open on Machine 2 (same agent!) so a buggy daemon
    # broadcasting to the agent actor would visibly wake Machine 2.
    m2_sess = ClaudeInteractiveSession(m2_shared, harness.model)
    m2_sess.start()
    try:
        ping_mark = f"M2_IDLE_{uuid.uuid4().hex[:8]}"
        pidx = harness.model.snapshot_index()
        m2_sess.send_line(make_ping_prompt(ping_mark))
        harness.model.wait_for(
            lambda ts: any(t.kind == "ping" and ping_mark in t.ping_marks_in_history for t in ts),
            since_index=pidx,
            timeout=20.0,
        )

        # Machine 1 asks the question in a real terminal session and closes it.
        sid = run_claude_terminal_and_close(
            m1_shared,
            harness.model,
            make_ask_prompt(req_id, harness.owner_id, "I-machine1", "Approve vendor invoice?"),
            req_id,
        )
        req = _wait_for_pending_request(harness, req_id)

        idx = harness.model.snapshot_index()
        harness.answer_request(req_id, req["rev"], ans)
        turns = _wait_for_wake_and_settle(harness, idx, 1, wake_timeout, settle, want_answer=ans)
        card = _inspect_card_after_wake(harness, req_id, m1_shared.actor_id, turns)
        return evaluate_story(
            StoryExpectation(
                story_id="I-second-machine",
                request_id=req_id,
                expected_machine=m1_shared.name,
                expected_answer=ans,
                expected_wakes=1,
                forbidden_machines=(m2_shared.name,),
                forbidden_ping_marks=(ping_mark,),
                expected_session_id=sid,
            ),
            turns,
            card,
        )
    finally:
        m2_sess.close()


# ---- Story J: late answer after the agent already went on with the fallback ----

def story_j_late_answer(
    harness: DayHarness, m1: Machine, m2: Machine, wake_timeout: float, settle: float
) -> Verdict:
    """After deadline passes and the agent reads the fallback, a late answer does not wake it and the card says so."""
    req_id = str(uuid.uuid4())
    ans_late = f"ANS_J_LATE_{uuid.uuid4().hex[:8]}"
    fallback_text = "Keep default timeout"
    sess = ClaudeInteractiveSession(m1, harness.model)
    sess.start()
    try:
        ask_sid = ask_in_claude_session(
            sess,
            harness.model,
            make_ask_prompt(
                req_id,
                harness.owner_id,
                "J-late-answer",
                "Raise timeout to 60s?",
                deadline_sec=3,
                fallback=fallback_text,
            ),
            req_id,
        )
        _wait_for_pending_request(harness, req_id)

        # Wait past the 3s deadline so the server projects state="fallback".
        time.sleep(4.0)
        # Agent checks the request via real `zack mcp` and reads the fallback -> records fallback: true receipt.
        read_in_claude_session(sess, harness.model, req_id)

        deadline = time.monotonic() + 10.0
        card = harness.inspect_card(req_id, m1.actor_id)
        while not card.has_fallback_receipt and time.monotonic() < deadline:
            time.sleep(0.25)
            card = harness.inspect_card(req_id, m1.actor_id)
        if not card.has_fallback_receipt:
            return Verdict(
                story_id="J-late-answer",
                passed=False,
                failure_code="missing_card_receipt",
                reasons=[f"[missing_card_receipt] agent read fallback but sync receipt lacked fallback=true: {card.receipts_for_req}"],
                summary="FAIL (missing_card_receipt): no fallback=true receipt recorded",
                metrics={"card_state": card.request_state, "receipts": card.receipts_for_req},
            )

        req_now = _wait_for_pending_request(harness, req_id)
        idx = harness.model.snapshot_index()
        harness.answer_request(req_id, req_now["rev"], ans_late)
        time.sleep(max(settle, 4.0))
        turns = harness.model.turns_since(idx)
        card = harness.inspect_card(req_id, m1.actor_id)
    finally:
        sess.close()

    verdict = evaluate_story(
        StoryExpectation(
            story_id="J-late-answer",
            request_id=req_id,
            expected_machine=m1.name,
            expected_answer=None,
            expected_wakes=0,
            forbidden_machines=(m2.name,),
            require_card_receipt=False,
            forbid_working_receipt=True,
            expected_session_id=ask_sid,
        ),
        turns,
        card,
    )
    extra_reasons: list[str] = []
    if card.request_state != "answered":
        extra_reasons.append(f"expected request state answered after late answer, got {card.request_state}")
    if not card.has_fallback_receipt:
        extra_reasons.append(f"fallback receipt missing after late answer: {card.receipts_for_req}")
    if "This answer came too late" not in card.html_text:
        extra_reasons.append(
            f"request card HTML did not state that the answer came too late (status={card.html_status})"
        )
    if extra_reasons:
        reasons = [*verdict.reasons, *extra_reasons]
        code = verdict.failure_code or "missing_card_receipt"
        return Verdict(
            story_id="J-late-answer",
            passed=False,
            failure_code=code,
            reasons=reasons,
            summary=f"FAIL ({code}): " + "; ".join(reasons),
            metrics={**verdict.metrics, "html_status": card.html_status},
        )
    return verdict


# Stories that extend PR #46's `scripts/day-test/run.py` without duplicating it.
ADDED_STORY_IDS = (
    "A-claude",
    "A-hosted",
    "E-before",
    "E-during",
    "E-after",
    "E-handover-kill",
    "F-two-agents",
    "F-two-answers",
    "G-offline",
    "H-withdrawn",
    "H-changed",
    "I-second-machine",
    "J-late-answer",
)

ALL_STORY_IDS = (
    "A-claude",
    "A-hosted",
    "A-codex",
    "A-opencode",
    "B-claude",
    "B-opencode",
    "C-claude",
    "D-claude",
    "E-before",
    "E-during",
    "E-after",
    "E-handover-kill",
    "F-two-agents",
    "F-two-answers",
    "G-offline",
    "H-withdrawn",
    "H-changed",
    "I-second-machine",
    "J-late-answer",
)

STORY_CLIENT: dict[str, str] = {
    "A-claude": "claude",
    "A-hosted": "claude",
    "A-codex": "codex",
    "A-opencode": "opencode",
    "B-claude": "claude",
    "B-opencode": "opencode",
    "C-claude": "claude",
    "D-claude": "claude",
    "E-before": "claude",
    "E-during": "claude",
    "E-after": "claude",
    "E-handover-kill": "claude",
    "F-two-agents": "claude",
    "F-two-answers": "claude",
    "G-offline": "claude",
    "H-withdrawn": "claude",
    "H-changed": "claude",
    "I-second-machine": "claude",
    "J-late-answer": "claude",
}
