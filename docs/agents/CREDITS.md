# Credits and Third-Party Notices

Zack's built-in agent skill set and session-start delivery adapt ideas, workflows, and selected phrasing from the following MIT-licensed open-source projects, reshaped for Zack's operation registry, writing rules, and multi-harness design.

| Project | Copyright | Licence | What Zack adapted |
| --- | --- | --- | --- |
| [`obra/superpowers`](https://github.com/obra/superpowers) | Copyright (c) 2025 Jesse Vincent | MIT | Shell `SessionStart` injector pattern emitting each harness's context field (`hookSpecificOutput.additionalContext` vs `additional_context`) and fresh-verification gate (`zack-ship`, `zack-work`). |
| [`shadcn/improve`](https://github.com/shadcn/improve) | Copyright (c) 2026 shadcn | MIT | Read-only senior planning pass writing commit-SHA-stamped, self-contained plans (`Planned at` drift check, command table, scope boundaries, machine-checkable done criteria, `STOP` hatches) in `zack-plan` and `zack-work`. |
| [`t3dotgg/tstack`](https://github.com/t3dotgg/tstack) | Copyright (c) 2026 Theo Browne | MIT | Bounded 3-round cross-model review loop with stable IDs and anti-diff-growth guard (`sol-loop` → `zack-review`); proof-gated `full-stop` default vs explicit `full-send` (`zack-ship`); DROP-vs-CONTINUE stale triage (`catch-up` → `zack-catchup`); contributor-credit preservation and untrusted-inheritance rule (`takeover` → `zack-takeover`). |
| [`cursor/plugins` (`pstack`)](https://github.com/cursor/plugins) | Copyright (c) 2026 Lauren Tan | MIT | Proceed-unasked on reversible work (`principle-never-block-on-the-human` → `zack`); safe `wip:` pause (`pause-safely` → `zack-handoff`); decision-first plain summaries (`ketchup` → `zack-catchup`); enforcement ladder structure → types → lint → test → docs (`correct` → `zack-learn`). |
| [`EveryInc/compound-engineering-plugin`](https://github.com/EveryInc/compound-engineering-plugin) | Copyright (c) 2025 Every | MIT | Self-healing install ledger preserving user edits (`zack skills`); top-loaded stop rules; pointer-first, redacted, untrusted-on-resume handoffs (`ce-handoff` → `zack-handoff`); one-lesson counterfactual gate, stale marking, and `settled`/`working` split (`ce-compound` & `CONCEPTS.md` → `zack-learn`); sizing test and semantic model tiers (`zack-plan`, `zack-orchestrate`). |
| [`garrytan/gstack`](https://github.com/garrytan/gstack) | Copyright (c) 2026 Garry Tan | MIT | Hard no-code office-hours gate, premise challenge, 2–3 distinct approaches before approval, and dated falsifiable `KILL/CONTINUE` test (`office-hours` → `zack-idea`). |
| [`garrytan/gbrain`](https://github.com/garrytan/gbrain) | Copyright (c) 2026 Garry Tan | MIT | Lookup-before-asking chain and hypothesis-led escalations (`resolve-before-asking` → `zack`). |
| [`yc-software/qm`](https://github.com/yc-software/qm) | Copyright (c) 2026 QM contributors | MIT | Never-secrets-in-chat credential handoff posture and scoped full-context transfers (`secret-drop`, `hand-off` → `zack`, `zack-handoff`). |

## Clean-room note

The idea of a reusable starter prompt library (`docs/agents/prompts/`) was inspired by hotkey prompt-queue tools such as Copper; Copper is closed-source and nothing from it was inspected or copied.

## MIT License (applies to each third-party project listed above)

```text
Copyright (c) 2025 Jesse Vincent (obra/superpowers)
Copyright (c) 2026 shadcn (shadcn/improve)
Copyright (c) 2026 Theo Browne (t3dotgg/tstack)
Copyright (c) 2026 Lauren Tan (cursor/plugins pstack)
Copyright (c) 2025 Every (EveryInc/compound-engineering-plugin)
Copyright (c) 2026 Garry Tan (garrytan/gstack, garrytan/gbrain)
Copyright (c) 2026 QM contributors (yc-software/qm)

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
