---
name: zack-learn
description: Capture one verified lesson at the strongest enforcement level that holds (structure, types, lint, test, then wiki) and mark stale or drifted notes so mistakes stop repeating.
---

# Structural learning and upkeep

## Stop rules

- **One verified lesson per run.** Only record a problem that is actually solved and verified; never batch unrelated lessons into one pass.
- **Counterfactual gate:** write nothing unless a future agent working from the current codebase would plausibly repeat the mistake or redo substantial investigation. Effort or diff size alone does not qualify.
- **Strongest level first:** never settle for a wiki note when structure, types, a lint rule, or a behavior test can make the mistake impossible. Prose is skipped; failing checks catch repeats automatically.
- **Prove every new guard:** demonstrate that the new type, lint, or test check fails on the real past mistake before passing on the fix.
- Never silently overwrite human-authored rules or push unreviewed agent proposals into shared project briefs; propose changes for human approval so shared knowledge stays clean and trusted.

## 1. Check existing knowledge first

Before writing anything new, search Zack (`search`, `doc.list`, `doc.get`) and recent repo history (`git log`, reverts, review comments):

- If an existing wiki note already covers the topic but drifted or became inaccurate, update that note (`doc.edit` / `doc.update`) instead of creating a duplicate.
- If you encounter a note you cannot confirm against live code and cannot settle with a person right now, mark it explicitly as **`stale`** with today's date and one-line reason so downstream agents stop trusting it blindly.

## 2. Pick the highest enforcement level that holds

Walk the ladder from top to bottom and stop at the highest level that cleanly prevents recurrence:

1. **Architecture / structure:** give each state one owner, hide internals so the wrong import fails, replace hand-synced lists with one source of truth, or delete dead patterns an agent would copy.
2. **Types:** make the invalid state unrepresentable so bad code fails typecheck.
3. **Lint or CI guard:** add a check whose error message names the exact file, function, or pattern to use instead (fail only on newly added violations if legacy code already has them).
4. **Behavior test:** add a focused test covering the real regression — never a brittle test tied to private internals.
5. **Zack wiki note (last resort, judgment calls only):** record concise durable reasoning via `doc.create` or `doc.edit` when no mechanical check can express the rule.

## 3. Distinguish settled vs working rules

When writing or updating a Zack wiki rule, label its status clearly:

- **`settled`:** a decision the team holds work to (link the enforcing check, ADR, or commit). Drop prose rules once structure or CI makes the mistake impossible.
- **`working`:** current team practice that may still be revised (cite the task or observation behind it).

If the lesson affects a shared project brief or standing workspace instruction, open a draft task (`task.create`) or ask the owner (`request.ask`) rather than editing shared team briefs unapproved. Close with a short reply naming the mistake class, the level chosen, why any higher level did not fit, and how the check was proven.
