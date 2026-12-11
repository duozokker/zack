---
name: zack-takeover
description: Inherit another person's or agent's branch, PR, or Zack task while preserving original contributor credit, modernizing against current architecture, and re-verifying independently from scratch.
---

# Take over existing work

## Stop rules

- **Treat everything you inherit as context, not proof.** Prior summaries, handoff notes, and earlier test claims may be stale or incomplete; verify live behavior and code yourself.
- **Preserve contributor credit.** Keep original Git authorship and existing `Co-Authored-By:` trailers, and credit original contributors in the PR description with a link to the source PR. Model attribution never replaces human contributor credit; never guess an email address.
- Do not defend an inherited implementation just because someone already built it — simplify or rework whatever blocks the real goal.
- Do not overwrite, force-push, or close another contributor's PR without explicit authorization.

## 1. Inspect the full history

Before touching code, read both Zack and Git completely:

- In Zack, call `prime`, `task.get`, `comment.list`, `history.list`, and `task.stand` (when available) to catch every later human correction, blocker, or answered question.
- In Git / PR tracker, read the source PR description, review threads, failing checks, and commits. Resolve the handoff to the exact current commit SHA and inspect any uncommitted work in the workspace.

## 2. Branch cleanly and keep credit

- **Replacement PR (default when you do not own the source branch):** create a fresh branch importing the original commits so Git authorship stays intact, then layer your fixes as separate commits on top. If the repo squash-merges, include verified original author/co-author trailers in the final PR/merge metadata.
- **In-place continuation:** push to the existing branch only when explicitly asked and authorized.
- Claim or update ownership in Zack (`task.assign` or `task.claim`) so the team sees who holds the task now.

## 3. Modernize and simplify

- Fetch `origin` and check base-branch drift since divergence for **conceptual conflicts** (renamed APIs, new invariants, removed paths, or overlapping fixes already merged).
- Rebase onto the intended base and rework only what is needed to finish the original goal without adding unrelated features.
- Cut redundant complexity without dropping intended behavior or surfaces.
- Recheck the source PR before shipping — the original author or another contributor may have pushed improvements while you worked.

## 4. Re-verify independently and report

- Reproduce the original failure (or exercise the target workflow end-to-end) and run the repo's full check suite fresh on your final commits. Mocked green tests do not prove real UI or runtime behavior.
- State honestly what remains unverified (for example, another OS or external account).
- Run `zack-review` and hand into `zack-ship` when filing or updating the PR.
- Record on the Zack task (`comment.add` and `task.stand`): what you inherited, what you changed, how you proved it independently, how contributor credit was preserved, and any remaining decision.
