---
name: zack-review
description: Run a bounded cross-model code review (at most three rounds) with a second model from another vendor, stable finding IDs, an anti-scope-creep guard, and an explicit ledger in Zack. Use it for changes to security, permissions, data, money or many files, or when a person asks.
---

# Bounded cross-model review

## Stop rules

- Use this when a change touches security, permissions, data, money or many files, or when a person asks for a review. Small, well-tested changes need none; each round costs a second model's full read.
- Default cap is **3 rounds total**. Extend to 5 only for security, auth, permissions, data loss, or concurrency while a `blocker` or `should` remains open with evidence, or when the human asks.
- Stop early on nits-only rounds. Declined nits, comment/doc tweaks, and trimming low-value tests never justify another round.
- **Cut before growing the diff.** Check `git diff --shortstat` each round; simplify or delete before adding helpers, caches, or options.
- Timeout, tool error, or budget expiry is never approval.
- Independence requires a separate context and, ideally, a second model from another vendor. If unavailable, run an adversarial self-check or ask the operator to run a second model — never claim unverified cross-model approval.

## 1. Lock scope and baseline

- Run `git status --short`. Keep unrelated dirty files out; scope to the changed paths or stop if inseparable.
- Pin one merge-base SHA (`git merge-base HEAD origin/<default-branch>`, or `HEAD` for uncommitted work) across every round.
- State intent and out-of-scope boundaries in 1–2 sentences.
- Run covering checks first so reviewers never debug broken code; note any pre-failing check in the brief.

## 2. Dispatch a second model (adversarial lens)

Use your harness's cross-model delegation tool to run a **second model from another vendor** in a fresh, read-only context (no edits, commits, pushes, or nested subagents). If your harness has one vendor only, use a fresh subagent on a distinct strong model and note that limit in the ledger.

Pass repo path, base SHA, intent, out-of-scope boundary, and check results with an adversarial "non-believer" lens: assume the change could be an empty shell, inspect callers and runtime behavior, catch broken intent and real bugs, and flag unnecessary code or redundant tests to delete.

- Severity: `blocker` = intended behavior wrong; `should` = real bug callers will hit within intent; `nit` = style, rare edge case, small optimization, or extra compatibility.
- Reply shape (stable IDs): `VERDICT: APPROVE | CHANGES` and `F1 [blocker|should|nit] <file>:<line> <claim>. Fix: <suggestion>`.

Do not edit scoped files while review runs or launch a second concurrent reviewer.

## 3. Answer findings and track the ledger

Verify every finding yourself against the live code before acting — a bare "add a test" ask that misses the repo's testing bar is a `nit` regardless of label.

- **Agree:** make the smallest fix (prefer deleting or narrowing over new abstractions) and prove it with a fresh check or repro.
- **Disagree:** explain why with concrete evidence (`file:line`, test output).
- **Nit or out of scope:** decline in one line; file real follow-ups as draft tasks (`task.create`).

Update a concise ledger (`id`, `severity`, `outcome`: `fixed` / `disagree` / `declined` + evidence) and check `git diff --shortstat`. For rounds 2–3, send the original brief, the full ledger, and the delta since the last round, instructing the reviewer to inspect only open IDs and changed code.

## 4. Close the loop in Zack

- **Agreed:** `APPROVE` on the current behavior diff with zero open `blocker`/`should` findings.
- **Stuck:** a finding stays disputed after two replies or budget ends — present both sides in 2–3 lines each and let the human decide (`request.ask` or task comment).

Post the compact review ledger (rounds, reviewer model if reported, diff before/after, fixed vs declined findings) to the Zack task (`comment.add`), then hand off to `zack-ship`.
