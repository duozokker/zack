# Zack setup: access, tokens and skill files

## Access

Your human picks what you may do: **read** (see tasks, wiki, time), **work** (also write drafts, comments, status, wiki, time) or **admin** (also trash, delete and manage). A call above that fails with `forbidden` and says which level it needs; ask your human to raise it under Agents, or leave the step to them. They can disconnect you at any time; then run `zack connect` again only if they want you back.

## Tokens (scripts and older setups)

`zk_` API tokens from the Agents page still work everywhere with full access: `ZACK_URL` plus `ZACK_TOKEN` in the environment, `zack login --url https://zack.example.test --token` to save one privately, or an `Authorization: Bearer` header. Prefer `zack connect` for agents.

Skill files: [Zack skill](https://zack.example.test/skills/zack/SKILL.md) · [versioned bundle](https://zack.example.test/skills/zack/manifest.json). `ZACK_URL=https://zack.example.test zack skills install` puts the base `zack` skill in `~/.claude/skills/zack/`, `~/.codex/skills/zack/` (copies under `~/.agents/skills/zack/` stay), `~/.cursor/skills/zack/` and `~/.gemini/skills/zack/` (`--client claude-code|codex|cursor|gemini` for one). `zack skills update` keeps edited files, `zack skills doctor` checks, `zack skills uninstall` removes.

## Persistent harness setup

`zack connect` installs a standing instruction block, the Zack skill, the Code
Mode MCP bridge and supported hooks for Claude Code, Codex, Gemini CLI,
Antigravity and Cursor. Its final sections show the local changes and any memory
files you may want to read, followed by the Zack manual. The inventory includes
paths, sizes and dates. The CLI does not open or upload the memory files.

| Hook | Cost |
| --- | --- |
| Session start, including Claude Code and Codex after compaction | Up to 6 KB of context. Up to 3 seconds for Zack. Uses a dated cache offline. |
| Human prompt | Local name lookup only, with a target under 50 ms. Up to 300 bytes when new names match. |
| End of turn | One history check bounded to 1.5 seconds when work warrants it. The checkpoint asks once. |
| Claude Code pre-compaction | About 50 tokens to keep open work and unrecorded findings in the summary. |
| Claude Code and Codex subagent start | Under 500 bytes. The parent records findings by default. |

The standing block is at most 1,536 bytes. Cursor uses its standing rule for
prompt guidance. Gemini CLI and Antigravity use their standing instructions
for delegation. `zack doctor` shows local setup and any Codex hook trust or
folder trust steps that apply. Cursor asks once to allow Zack when its
allowlist is managed in the editor.

Use `ZACK_HOOKS=off` for one shell, `zack hook remove` to remove local hooks,
or `zack connect --remove` to remove the harness setup Zack installed.
Removal preserves entries you changed. Use `zack logout` to remove the
CLI credential and the Zack Agents page to revoke the connection.
