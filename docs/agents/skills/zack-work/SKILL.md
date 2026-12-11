---
name: zack-work
description: Execute a plan or Zack task in an isolated Git worktree with test-first development where a test can exist, strict scope discipline, and objective proof collected as you go.
---

# Execute work in a worktree

## Stop rules

- Isolate code work in a dedicated Git worktree and branch; never edit directly on the default branch or dirty another session's working tree.
- When executing a plan, run its `Planned at` drift check first. If in-scope files drifted against the plan's excerpts, or any STOP condition triggers (verification fails twice, a required change leaves scope, or a core assumption fails), stop and report instead of improvising.
- Treat the marginal cost of completeness as near zero: deliver working code, tests, and updated docs — never ship a workaround or offer to "table this for later" when the real fix is within reach.
- Report a check as passing only if you ran it in this session and read its output.
- Never touch secrets or print credential values into diffs, logs, or Zack comments.

## 1. Claim and orient

- Call `prime`, then read the task (`task.get`), comments (`comment.list`), current `task.stand`, project (`project.get`), and linked wiki docs (`doc.get`).
- If taking unassigned easy work from the Pinnwand, claim it atomically with `task.claim`. For an assigned task, move it to `doing` (`task.status`). When tracking billable or project hours for your human owner, start a timer with `time.start`.
- Create or verify your dedicated Git worktree and branch from the intended base commit. If running under a background worker (`run.start`), stay inside the leased checkout and commit.

## 2. Build test-first and step by step

- **Bug fixes and testable behavior:** reproduce the failure first or write a failing test that isolates the root cause. Confirm it fails for the right reason before writing the fix.
- **Minimal, clean implementation:** follow the plan's steps and the repo's conventions. Keep edits strictly inside the agreed scope; delete dead paths instead of layering compat shims.
- **Check when it tells you something new:** run a check after a change it covers; the finished change passes the repository's full gate.
- **Do not block unnecessarily:** decide reversible local details yourself and note any genuine deviation from the plan with its reason. If a real blocker or irreversible call appears, file `request.ask` (with recommendation and fallback) or `task.block`, then finish independent work first.

## 3. Collect objective proof as you go

Record concrete, observable evidence before handing off to review or shipping:

- Fresh command outputs for typecheck, lint, unit/integration tests, and build (zero failures, zero regressions).
- For UI, CLI, or runtime flows: exercise the live feature directly and capture proof (recorded flow, screenshot, API response, or runtime log) — mocked green tests do not prove real behavior.
- Remove throwaway reproduction scripts unless they clear the repo's permanent test bar.

## 4. Keep Zack current

- Commit cleanly in small logical units matching the repo's commit style.
- Post concise progress or completion evidence (`comment.add`) and update `task.stand` (`goal`, `done`, `next`, `where`, `open`). Stop any running timer (`time.stop`).
- Hand finished changes into `zack-review` and `zack-ship`, or pause cleanly with `zack-handoff` if work stops mid-flight.
