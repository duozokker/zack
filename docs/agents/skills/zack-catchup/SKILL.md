---
name: zack-catchup
description: Triage open and stale work into DROP or CONTINUE, prioritize the backlog into a concrete work package, and present every pending human decision so it can be answered in one tap.
---

# Catch up, stale triage, and pending calls

## Stop rules

- Verify live state before proposing any close, rebase, or cleanup; stale thread memory and old comments routinely disagree with `origin/main` and Zack.
- Never close pull requests, comment on teammates' pull requests, or trash/reject Zack tasks without explicit human approval. Propose those actions through Zack's Inbox (`request.approval` or `request.ask`) and wait for a yes.
- Choose **DROP** only when live evidence is unambiguous (already merged, fixed, or superseded); choose **CONTINUE** for borderline calls.
- Never touch a teammate's PR or delete shared data. Stop task-started processes only by recorded handle (PID verified by command line, branch, or temp DB name), never blindly by port or `pkill -f`.
- Never hide pending human decisions behind counts or links. Every call waiting on the person must be decidable from your summary alone in one tap.

## 1. Gather live state

Read Zack and Git together (read-only first):

- Call `prime`, `inbox.list`, `task.list`, `run.list`, and `request.list` to see open assignments, drafts, expiring backlog items, blockers, and pending requests.
- Check live Git and PR state (`git fetch origin`, open branches, PR status, CI checks, and reviews) to see what already landed or drifted.

## 2. Decide DROP vs CONTINUE on stale items

- **DROP (clearly obsolete — propose, do not execute unilaterally):**
  - Submit an Inbox approval or choice (`request.approval` or `request.ask`) listing the exact obsolete PRs to close, any teammate PR comment to post (linking yours while keeping shared issues open), and any obsolete Zack tasks/drafts for the human to reject or move to `trash` (draft rejection via `task.reject` is a human action).
  - Execute PR closes or comments only after the human explicitly approves (`request.consume` for gated actions). Clean up only recorded temporary local resources; leave human-owned dirty files untouched and note them.
- **CONTINUE (still needed):**
  - Check base-branch changes for **conceptual conflicts** (changed APIs, invariants, or moved paths), not just a clean rebase. If the approach no longer fits, stop before pushing and name the smallest credible rework.
  - Rebase clean local branches onto latest base (or propose pushing a rebased PR if remote history changes), verify with `git range-diff`, and run focused checks.
  - Give a 15-second plain-language scan (no commit dumps): **What this is** (1 sentence), **Where it's at** (task/PR link + live state), **What's left** (1–3 concrete bullets), **Next step** (one action or decision, recommendation first).

## 3. Backlog triage (when planning a day or sprint)

Group open work across Zack (`task.list`, `idea.list`, `project.list`) and connected trackers into four crisp buckets:

1. **Must do next:** blockers, regressions, due/expiring commitments.
2. **High-leverage ready now:** clear, unblocked items worth executing immediately.
3. **Defer or drop (for human approval):** stale, low-value, or out-of-scope items (recommend keeping via `task.extend`, rejecting drafts, or moving to `trash`).
4. **Ordered next batch:** concrete sequence of the top 3–5 tasks with suggested owners or workers (`worker.list`).

## 4. Present pending decisions for one-tap answers

Open with one sentence naming what waits on the person (or confirming nothing does). For each pending call, lead with your recommendation and one-line reason, give 2–4 options with gains, costs, risk (even when low), and deadline impact. Ask each one with `request.ask` (never as a task or a chat question) and acknowledge resolved ones (`request.ack` / `inbox.clear`).
