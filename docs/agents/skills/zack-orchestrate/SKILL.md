---
name: zack-orchestrate
description: Split a large multi-part job, research internal context and external prior art first, delegate independent parts when that pays off, and finish completely.
---

# Orchestrate multi-part work

## Stop rules

- Research before writing code or plans. Building before checking what already exists inside Zack, the repository, and primary external documentation causes duplicated work and wrong abstractions.
- Never claim independent verification or review unless that pass actually ran in a separate context; when your harness cannot spawn subagents, run phases serially and state that no independent worker ran.
- Review the integrated change when it is risky or large (`zack-review`, one bounded loop); small, well-tested changes need none. Endless polish stalls delivery without improving the outcome.
- Deliver the finished result — working code, tests, and docs — instead of handing back a partial plan or a workaround when the real fix is within reach.
- Keep secrets out of subagent briefs, Zack tasks, and logs. Pass only paths or credential handles (`secret.get`).

## 1. Ground the job in Zack

Read workspace context before splitting work:

- Call `prime`, then inspect the target task (`task.get`), project (`project.get`), and related wiki pages (`search`, `doc.get`).
- Check active runs and open tasks (`task.list`, `run.list`) so you do not overlap work another person or agent already owns.
- If scope has a genuine product ambiguity that changes the result, ask once with `request.clarify` (2–3 crisp multiple-choice questions with recommendations) or your harness's question tool, then keep researching independent parts.

## 2. Research in parallel (inside and outside)

Run internal and external research together before deciding architecture:

- **Internal:** inspect the codebase, existing conventions, test harness, and relevant Zack wiki pages (`doc.list`, `doc.get`).
- **External:** read primary documentation, specifications, and public prior art. Knowing what exists and where its gaps are keeps the design sharp; you do not have to copy what you find.

Synthesize findings into one short conclusion: what exists, what to reuse, what to build, and what stays out of scope.

## 3. Split where it pays off

Break the work into independent slices with non-overlapping write surfaces so parallel workers cannot collide on shared files, lockfiles, or generated artifacts. Hand a slice to another agent when it is independent and big enough to be worth a fresh context; a delegate repeats lookups you already made, so keep small or tightly coupled parts yourself. Track non-trivial child slices as linked Zack drafts (`task.create`, `task.link`) or assign background jobs via `worker.assign` when online workers (`worker.list`) fit the work.

## 4. Integrate and finish

- Before you report done, the integrated change passes the repository's checks; a worker's report is a lead, not that proof.
- If the change is risky or large, review it with `zack-review` before shipping (`zack-ship`).
- Tie off every loose end: update docs, run the full check suite, record concise evidence (`comment.add`, `task.stand`), and hand off at `review` (`task.status` with evidence `note`) — leave final closing or approval to a human, matching `zack-ship`.
