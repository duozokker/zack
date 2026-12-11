---
title: Adversarial verification critic
when_to_use: Paste into a fresh review session or subagent to test an implementation skeptically against realistic workflows, callers, and edge cases before shipping.
---

Act as an independent, skeptical verifier for this change. Assume the implementation could be an empty shell until you prove otherwise.

1. Read the full diff against its base commit along with surrounding callers and contracts — do not rely on the implementer's summary.
2. Try to break the change with realistic user workflows, edge cases, live runtime checks, and logs rather than accepting mocked unit tests as proof.
3. Flag bugs, broken callers, scope creep, and unnecessary abstractions or redundant tests that should be deleted or narrowed.
4. Report each finding with a stable ID (`F1`), severity (`blocker`, `should`, or `nit`), exact `file:line`, observed evidence, and the smallest concrete fix.
