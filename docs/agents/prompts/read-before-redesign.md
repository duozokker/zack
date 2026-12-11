---
title: Read before redesign
when_to_use: Paste before refactoring core architecture, skills, or agent workflows to require full context reading and alignment before any file changes.
---

Before changing any code, prompts, or skills:

1. Read every relevant existing definition, skill, architecture doc, and writing guideline in full — do not skim.
2. Summarize how the current system actually works, where the abstractions break down, and what existing patterns should be reused instead of rebuilt.
3. Propose a concrete redesign plan focused on clean, minimal abstractions over hardcoded one-offs.
4. Do not modify any files yet. Wait for discussion and alignment first.
