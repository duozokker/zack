#!/usr/bin/env python3
"""Runner for the Zack black-box day test (selftest + Stories A through I).

Example:
  python3 tests/day/run.py --zack-bin-dir target/debug --client-bin-dir tests/day/.clients/node_modules/.bin
"""
from __future__ import annotations

import argparse
import dataclasses
import json
import os
import pathlib
import shutil
import sys
import time
import traceback
import uuid
from typing import Any

HERE = pathlib.Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

from harness import DayHarness, HarnessError, Verdict, safe_work_parent
from selftest import run_selftests
from stories import (
    ADDED_STORY_IDS,
    ALL_STORY_IDS,
    STORY_CLIENT,
    story_a_claude,
    story_a_codex,
    story_a_hosted,
    story_a_opencode,
    story_b_claude,
    story_b_opencode,
    story_c_claude,
    story_d_claude,
    story_e_after,
    story_e_before,
    story_e_during,
    story_e_handover_kill,
    story_f_two_agents,
    story_f_two_answers,
    story_g_offline,
    story_h_changed,
    story_h_withdrawn,
    story_i_second_machine,
    story_j_late_answer,
)


def _load_xfail(path: pathlib.Path) -> dict[str, dict[str, Any]]:
    if not path.is_file():
        return {}
    return json.loads(path.read_text("utf-8")).get("expected_failures") or {}


def _format_markdown(
    selftest_rows: list[tuple[str, bool, str]],
    story_rows: list[dict[str, Any]],
    elapsed: float,
) -> str:
    lines = [
        "# Day test results",
        "",
        f"Total runtime: `{elapsed:.1f}s`",
        "",
        "## Stand-in self-check",
        "",
        "| Check | Result | Detail |",
        "|---|---|---|",
    ]
    for name, ok, detail in selftest_rows:
        lines.append(f"| `{name}` | {'PASS' if ok else 'FAIL'} | {detail.replace('|', '/')} |")
    lines += [
        "",
        "## Stories A to I (real zack-server + Postgres + real clients + fake localhost model)",
        "",
        "| Story | Status | Time | Failure code | What happened |",
        "|---|---|---:|---|---|",
    ]
    for row in story_rows:
        lines.append(
            f"| `{row['story']}` | **{row['status']}** | {row['seconds']:.1f}s | "
            f"`{row['failure_code'] or '-'}` | {row['summary'].replace('|', '/')} |"
        )
    lines.append("")
    return "\n".join(lines)


def main() -> int:
    ap = argparse.ArgumentParser(description="Run Zack black-box day tests (Stories A to I).")
    ap.add_argument(
        "--db",
        default=os.environ.get("DATABASE_URL", "postgres://zack:zack@127.0.0.1:54517/zack_dc_day_test"),
        help="Loopback Postgres DATABASE_URL",
    )
    ap.add_argument("--zack-bin-dir", default=None, help="Directory holding zack and zack-server binaries")
    ap.add_argument("--migrations-dir", default=None, help="Directory holding SQL migrations (default: <repo>/migrations)")
    ap.add_argument("--client-bin-dir", default=None, help="Directory holding pinned claude, codex, opencode binaries")
    ap.add_argument("--work-dir", default=None, help="Scratch directory (must not be under /tmp for Codex)")
    ap.add_argument("--stories", default="all", help="Story set: 'all' (full A-J), 'added' (cases beside #46), 'none', or comma-separated IDs")
    ap.add_argument("--client", default="all", choices=("all", "claude", "codex", "opencode"), help="Run only stories for this client")
    ap.add_argument("--skip-selftest", action="store_true", help="Skip the stand-in self-check")
    ap.add_argument("--strict", action="store_true", help="Ignore xfail.json (every story must pass)")
    ap.add_argument("--xfail-file", default=str(HERE / "xfail.json"))
    ap.add_argument("--wake-timeout", type=float, default=6.0, help="Seconds to wait for wake delivery per story")
    ap.add_argument("--settle", type=float, default=2.5, help="Extra seconds after wake to catch duplicate starts")
    ap.add_argument("--json-out", default=None, help="Write structured JSON report to this path")
    ap.add_argument("--report-md", default=None, help="Write markdown summary table to this path")
    ap.add_argument("--keep", action="store_true", help="Keep work directory after exit for debugging")
    args = ap.parse_args()

    repo = HERE.parents[1]
    zack_bin_dir = pathlib.Path(args.zack_bin_dir or os.environ.get("ZACK_BIN_DIR") or (repo / "target/debug"))
    default_clients = HERE / ".clients/node_modules/.bin"
    client_bin_dir: pathlib.Path | None = None
    if args.client_bin_dir:
        client_bin_dir = pathlib.Path(args.client_bin_dir)
    elif default_clients.is_dir():
        client_bin_dir = default_clients

    work_dir = pathlib.Path(
        args.work_dir or (safe_work_parent() / uuid.uuid4().hex[:6])
    ).resolve()

    if args.stories == "all":
        selected = list(ALL_STORY_IDS)
    elif args.stories == "added":
        selected = list(ADDED_STORY_IDS)
    elif args.stories == "none":
        selected = []
    else:
        selected = [s.strip() for s in args.stories.split(",") if s.strip()]
        unknown = [s for s in selected if s not in ALL_STORY_IDS]
        if unknown:
            print(f"Unknown story id(s): {unknown}. Valid: {list(ALL_STORY_IDS)}", file=sys.stderr)
            return 2

    if args.client != "all":
        selected = [s for s in selected if STORY_CLIENT.get(s) == args.client]

    xfail_map = {} if args.strict else _load_xfail(pathlib.Path(args.xfail_file))

    started = time.monotonic()
    migrations_dir = pathlib.Path(args.migrations_dir) if args.migrations_dir else None
    harness = DayHarness(repo, work_dir, args.db, zack_bin_dir, client_bin_dir, migrations_dir=migrations_dir)
    selftest_rows: list[tuple[str, bool, str]] = []
    story_rows: list[dict[str, Any]] = []
    hard_failures = 0

    try:
        harness.start()
        m1 = harness.add_machine("m1", "day-alpha")
        m2 = harness.add_machine("m2", "day-beta")
        m1s = harness.add_machine("m1s", "day-shared")
        m2s = harness.add_machine("m2s", "day-shared")

        if not args.skip_selftest:
            print("==> Stand-in self-check (good must pass; double_start / wrong_session / wrong_machine / lost_answer / false_working must fail)", flush=True)
            selftest_rows = run_selftests(harness, m1, m2, m1s, m2s)
            for name, ok, detail in selftest_rows:
                tag = "PASS" if ok else "FAIL"
                print(f"  [{tag}] {name}: {detail}", flush=True)
                if not ok:
                    hard_failures += 1

        if selected:
            harness.start_daemon(m1)
            harness.start_daemon(m2)
            harness.start_daemon(m1s)
            harness.start_daemon(m2s)
            print("==> Stories A to I (real zack-server + Postgres + real clients + localhost fake model)", flush=True)

        dispatch = {
            "A-claude": lambda: story_a_claude(harness, m1, m2, args.wake_timeout, args.settle),
            "A-hosted": lambda: story_a_hosted(harness, m1, m2, args.wake_timeout, args.settle),
            "A-codex": lambda: story_a_codex(harness, m1, m2, args.wake_timeout, args.settle),
            "A-opencode": lambda: story_a_opencode(harness, m1, m2, args.wake_timeout, args.settle),
            "B-claude": lambda: story_b_claude(harness, m1, m2, args.wake_timeout, args.settle),
            "B-opencode": lambda: story_b_opencode(harness, m1, m2, args.wake_timeout, args.settle),
            "C-claude": lambda: story_c_claude(harness, m1, m2, args.wake_timeout, args.settle),
            "D-claude": lambda: story_d_claude(harness, m1, m2, args.wake_timeout, args.settle),
            "E-before": lambda: story_e_before(harness, m1, m2, args.wake_timeout, args.settle),
            "E-during": lambda: story_e_during(harness, m1, m2, args.wake_timeout, args.settle),
            "E-after": lambda: story_e_after(harness, m1, m2, args.wake_timeout, args.settle),
            "E-handover-kill": lambda: story_e_handover_kill(harness, m1, m2, args.wake_timeout, args.settle),
            "F-two-agents": lambda: story_f_two_agents(harness, m1, m2, args.wake_timeout, args.settle),
            "F-two-answers": lambda: story_f_two_answers(harness, m1, m2, args.wake_timeout, args.settle),
            "G-offline": lambda: story_g_offline(harness, m1, m2, args.wake_timeout, args.settle),
            "H-withdrawn": lambda: story_h_withdrawn(harness, m1, m2, args.wake_timeout, args.settle),
            "H-changed": lambda: story_h_changed(harness, m1, m2, args.wake_timeout, args.settle),
            "I-second-machine": lambda: story_i_second_machine(harness, m1s, m2s, args.wake_timeout, args.settle),
            "J-late-answer": lambda: story_j_late_answer(harness, m1, m2, args.wake_timeout, args.settle),
        }

        for sid in selected:
            t0 = time.monotonic()
            harness.model.reset_events()
            # Ensure daemons are up at the start of every story.
            for m in (m1, m2, m1s, m2s):
                harness.start_daemon(m)
            try:
                verdict: Verdict = dispatch[sid]()
                dt = time.monotonic() - t0
                xf = xfail_map.get(sid)
                if verdict.passed:
                    status = "XPASS" if xf else "PASS"
                elif xf and verdict.failure_code in xf.get("codes", []):
                    status = "XFAIL"
                else:
                    status = "FAIL"
                    hard_failures += 1
                row = {
                    "story": sid,
                    "status": status,
                    "seconds": round(dt, 2),
                    "failure_code": verdict.failure_code,
                    "summary": verdict.summary,
                    "reasons": verdict.reasons,
                    "metrics": verdict.metrics,
                    "xfail_reason": xf.get("reason") if xf else None,
                }
            except Exception as exc:
                dt = time.monotonic() - t0
                hard_failures += 1
                row = {
                    "story": sid,
                    "status": "ERROR",
                    "seconds": round(dt, 2),
                    "failure_code": "harness_error",
                    "summary": f"ERROR: {exc}",
                    "reasons": [traceback.format_exc()[-1000:]],
                    "metrics": {},
                    "xfail_reason": None,
                }
            if row["status"] in ("FAIL", "ERROR"):
                dump_path = work_dir / f"failed-{sid}.jsonl"
                try:
                    with open(dump_path, "w", encoding="utf-8") as df:
                        for turn in harness.model.turns_since(0):
                            df.write(json.dumps(dataclasses.asdict(turn)) + "\n")
                except OSError:
                    pass
            story_rows.append(row)
            print(f"  [{row['status']:5s}] {sid:18s} ({row['seconds']:4.1f}s) {row['summary']}", flush=True)

        elapsed = time.monotonic() - started
        counts: dict[str, int] = {}
        for r in story_rows:
            counts[r["status"]] = counts.get(r["status"], 0) + 1
        print(f"\nDone in {elapsed:.1f}s. Stories: {counts}. Hard failures: {hard_failures}.", flush=True)

        if args.json_out:
            p = pathlib.Path(args.json_out)
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(json.dumps({
                "elapsed_seconds": round(elapsed, 2),
                "hard_failures": hard_failures,
                "selftest": [{"name": n, "ok": o, "detail": d} for n, o, d in selftest_rows],
                "stories": story_rows,
            }, indent=2) + "\n", encoding="utf-8")

        if args.report_md:
            p = pathlib.Path(args.report_md)
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(_format_markdown(selftest_rows, story_rows, elapsed), encoding="utf-8")

        return 1 if hard_failures else 0
    finally:
        harness.stop()
        if args.keep or hard_failures > 0:
            # Remove Unix domain sockets so CI artifact upload archives the full work dir cleanly.
            for sock in work_dir.rglob("*.sock"):
                try:
                    sock.unlink()
                except OSError:
                    pass
        else:
            shutil.rmtree(work_dir, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
