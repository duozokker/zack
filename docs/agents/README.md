# Zack Agent Skill Set

Zack ships one compact base skill (`zack`), ten optional workflow skills, and ten reusable starter prompts so teams can standardize agent habits without forcing process skills on anyone unasked.

## Install

```sh
zack skills install
```

- **Base only by default:** installs `zack` and its references into Claude Code (`~/.claude/skills`), Codex (`~/.codex/skills`), Cursor (`~/.cursor/skills`), and Gemini CLI (`~/.gemini/skills`).
- **Opt-in workflow skills:** inspect them with `zack skills --list`, then install all with `zack skills install --all` or pick a subset with `zack skills install --only zack,zack-plan`.
- **Pinned bundle trust:** the CLI installs only skill files bundled into its own build (pinned by SHA-256). The server's `/skills/manifest.json` is consulted only to advise running `zack update` when a newer CLI release exists.
- **Edit-preserving ledger & safe paths:** updates replace only untouched files Zack wrote, never silently adopt pre-existing files, reject symlinked descendants beneath the skills root, and remove skills that left the bundle. Check state with `zack skills doctor`; remove managed files with `zack skills uninstall`.
- **MCP-only clients:** read the base skill (`skill`), its references (`skill/<ref>`), optional workflow skills (`skills/<name>`), and starter prompts (`prompt/<slug>`) via `zack_docs`.

## Skills

| Skill | Default | Job |
| --- | --- | --- |
| [`zack`](skill/SKILL.md) | Yes | Base skill: call `prime`, search Zack before asking, send structured Inbox requests, write short plain text, keep secrets out of chat. |
| [`zack-orchestrate`](skills/zack-orchestrate/SKILL.md) | Opt-in | Split multi-part work, research inside and outside first, route by semantic model tier, run one bounded review, hand off at `review`. |
| [`zack-idea`](skills/zack-idea/SKILL.md) | Opt-in | No-code office hours: challenge premises, compare 2–3 approaches, write a one-page record with a dated falsifiable test, and file in Ideenbörse. |
| [`zack-plan`](skills/zack-plan/SKILL.md) | Opt-in | Read-only senior pass that reads existing definitions in full and writes a commit-stamped, self-contained plan with command gates and stop conditions. |
| [`zack-work`](skills/zack-work/SKILL.md) | Opt-in | Execute a plan or Zack task in an isolated worktree with test-first checks and objective proof collected along the way. |
| [`zack-review`](skills/zack-review/SKILL.md) | Opt-in | Bounded 3-round cross-model review with stable finding IDs, early stop on nits, and an anti-scope-creep guard. |
| [`zack-ship`](skills/zack-ship/SKILL.md) | Opt-in | Proof-first PR filing and watching; stops before merge by default (`full-stop`), merges only on explicit authorization (`full-send`), never closes tickets automatically. |
| [`zack-handoff`](skills/zack-handoff/SKILL.md) | Opt-in | Safe `wip:` pause and redacted, pointer-first handoff through Zack, including goal-driven handoffs to local computer-use agents. |
| [`zack-catchup`](skills/zack-catchup/SKILL.md) | Opt-in | DROP-vs-CONTINUE stale triage (proposing closes/cleanups for human approval), backlog triage, and plain-language summaries of pending decisions. |
| [`zack-takeover`](skills/zack-takeover/SKILL.md) | Opt-in | Inherit another person's or agent's branch or task while preserving contributor credit, modernizing, and re-verifying independently. |
| [`zack-learn`](skills/zack-learn/SKILL.md) | Opt-in | Capture one verified lesson at the highest enforcement level that holds (structure, types, lint, test, then wiki) and mark stale notes. |

## Starter prompts

Ready-to-paste prompts live under [`docs/agents/prompts/`](prompts/) (read via `zack_docs` as `prompt/<slug>` or HTTP at `/skills/prompts/<slug>.md`):

- `deepen-prompt`, `complete-implementation`, `direct-working-style`, `backlog-triage`, `autonomous-video-production`, `computer-use-handoff`, `orchestrate-subagents`, `read-before-redesign`, `adversarial-critic`, `decision-brief`.

## Optional session-start hook

`zack skills install --hooks` (macOS/Linux; preview first with `--dry-run`) writes a POSIX `sh` + `curl` script (`~/.config/zack/session-start.sh`, `0700`) and records exact hook entries in a ledger (`~/.config/zack/session-hooks-ledger.json`, `0600`) for Claude Code, Codex, Cursor, and Gemini CLI while preserving existing settings permissions and local edits.

- Injects compact core rules plus read-only `prime` headline items strictly under **1,500 bytes** (<1.5 KiB).
- Never mentions operations of optional workspace areas that are switched off (`ideas`, `asse`, `wiki`, `time`, `runner`, `slack`).
- Calls `prime` read-only (`X-Zack-Via: mcp-readonly`) so `prime --since last` never misses earlier changes, validates `http(s)` URLs, hardens `curl` (`-q --globoff --proto '=http,https' --`), runs one bounded 3s transfer, exits silently (`{}`) offline, and passes tokens only on `curl` stdin.
- `zack skills uninstall` removes only exact entries and files Zack created; pre-existing settings files and local edits are preserved.

## How to add a skill

1. Create `docs/agents/skills/<name>/SKILL.md` with lowercase kebab-case name `zack-<topic>` and YAML front matter (`name` matching the directory and a concrete `description`).
2. Put `## Stop rules` right at the top and explain the reason behind each rule. Keep the whole file under **4,096 bytes** so no harness truncates the tail.
3. Name real Zack operations from `packages/core/src/ops/` (or list upcoming operations in `packages/cli/src/skill-set-allowlist.ts`). Never hardcode model slugs, harness-only tools without fallback, or private names.
4. Add a row to the table above and include any MIT attribution and copyright notice in [`CREDITS.md`](CREDITS.md).
5. Run `bun run typecheck && bun run lint && bun run test` — the guard suite verifies front matter, byte caps, operation names, and bundle digests automatically.
