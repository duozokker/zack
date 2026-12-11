---
name: zack-ship
description: Ship verified changes with fresh observed proof first, open and watch the pull request, stop before merge by default (merge only when explicitly authorized), and never close tickets automatically.
---

# Proof-gated shipping

## Stop rules

- **Default mode is stop before merge (`full-stop`).** Leave the PR open, green, and ready for the human. Merge only when the person explicitly authorized full autonomy (`full-send`) AND the merge gate passes.
- **Never close a Zack task or external issue automatically.** Move reviewed work to `review` (`task.status` or `run.finish`) and let humans close or `task.approve`; `big` tasks always require owner approval.
- **No completion claims without fresh observed verification** in this session. Confidence, an earlier run, or a subagent's report is never proof.
- Never push directly to the default branch, bypass branch protection, use `--admin`, or force-push a shared branch (`--force-with-lease` is only for your own PR branch after a rebase).
- Delete throwaway reproduction tests before committing unless they clear the repo's permanent testing bar.

## 1. Collect proof first

Before filing or updating a PR, prove every behavior change directly:

1. **Reproduce → fix → observe:** watch the original failure happen, apply the minimal fix, and observe the exact same check pass.
2. **Run the repo's full gate:** execute the real typecheck, lint, test, and build commands and read their complete output and exit codes.
3. **Verify live UX and runtime:** for UI, CLI, or server flows, run the real app and observe the behavior directly (screenshots, recordings, or live HTTP/CLI output); mocked green tests do not prove the user experience works.
4. If a change cannot be proven directly, stop and state what remains unverified instead of pretending full confidence.

## 2. Rebase, review, and file the PR

- Fetch the latest default branch, rebase cleanly, and verify no conceptual conflicts slipped in.
- Ensure a bounded review (`zack-review`) covers the current behavior diff.
- Open or update the pull request with a concise Verification note: root cause, fix summary, observed proof (commands, counts, or permanent media/log links), tests kept (`Tests kept: none` is fine when ephemeral proof sufficed), and any residual risk.

## 3. Watch checks and reviews

Stay with the PR until CI checks and automated reviews settle (use your harness's PR watch primitive when available; never tight-loop with shell `sleep`). Fix genuine findings and CI failures, proving each fix before pushing again. Dismiss false positives with a concrete one-line reason.

## 4. Gate and hand off (or merge if authorized)

Check every merge-gate condition on the latest head commit:

- Proof covers every behavior change in the diff.
- Required CI checks pass.
- Automated reviews settled and no human reviewer requests changes.
- Branch is up to date and mergeable; auto-merge and merge queues are disabled in `full-stop` mode.

Then finish cleanly:

- **Default (`full-stop`):** stop with the PR open and unmerged. Post the PR link, head SHA, proof summary, and any open decision on the Zack task (`comment.add`), update `task.stand`, and set `task.status` to `review` with a one-line evidence `note` (or `run.finish` inside a background worker).
- **Explicit full autonomy (`full-send`):** if Zack's action policy requires Freigabe for merging or external delivery, submit the exact payload via `request.approval` and consume it with `request.consume` first. Merge through the repo's configured method, log the merge commit and PR link (`comment.add`, `timeline.add`), and leave external issue closing to maintainers.
