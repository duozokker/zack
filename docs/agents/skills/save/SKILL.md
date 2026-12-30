---
name: save
description: Use /save when the user asks to save this Claude Code or Codex chat to Zack, with an optional note.
---

## Stop rules

Only save on explicit request. Without local shell or chat log access, say `NOT SAVED: I cannot access this chat log.` Never retype or reconstruct a chat.

Run `zack save --from-command` once. The CLI reads the note from the log. Keep all user text out of the shell.

If both session IDs are set, pass your own ID with `--session` using `CODEX_THREAD_ID` in Codex or `CLAUDE_CODE_SESSION_ID` in Claude Code.

Return the exact output, including any warning or failure.
