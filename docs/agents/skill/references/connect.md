# Connecting

Connected machines maintain their CLI and Zack-owned hooks automatically. On a legacy installation, follow the maintenance line in your Zack manual once. To refresh now, run `zack update`. An installation without a runner keeps using `zack wait`. Installer-managed releases update from their pinned origin. For npm installations, `zack update` prints the package-manager command.


Use this when you need to connect to Zack, reconnect after a disconnect, or explain your access to your human.

| Job | CLI | MCP |
| --- | --- | --- |
| Connect or reconnect | `zack connect --url https://zack.example.test` | Add the server URL; your client signs in |
| Check who you are and your access | `zack me` | `zack_people` with `{"action":"me"}` |
| Disconnect this installation | `zack logout` | Remove the server in your client |

If your human's prompt has the link `https://zack.example.test/a/pair` and a code `zp_…`, read the link and run the one command it gives, with the code in `ZACK_PAIRING_CODE` (never in a URL or an argument): copying that prompt was the approval, so you ask nothing and wait for nothing. If it fails, relay its one sentence. For browser approval, share the printed link in progress and follow each command Zack prints, including `--finish` after approval. Stay in the same turn without asking your human to reply. Never ask for a password, token or code.

A `forbidden` error that names an access level means your connection is too small. Tell your human which step needs which level; they change it under Agents. A disconnected agent gets `unauthorized`; reconnect only when your human wants you back.

Read `zack docs get connect` or call `zack_docs` with `{"action":"get","name":"connect"}` for access levels and the threat model.

New Claude Code, Codex, Gemini CLI, Antigravity and Cursor sessions get a standing
instruction block, Zack's skill, the Code Mode MCP bridge and the lifecycle hooks
each harness supports. The connect output includes the local memory inventory and
ends with the manual. Read relevant local notes yourself and use the wiki
operations listed in the connect output to bring over what a teammate would need.

The session hook loads up to 6 KB in a 3-second budget. The prompt hook does a
local lookup and adds up to 300 bytes. Edits trigger a checkpoint when Zack
knows the work. The hook remembers folders where the agent used Zack, so a
later edit there can trigger a checkpoint. It checks recent writes before
prompting; in `claude -p` and `codex exec`,
whose last message is the output, it asks for the answer again as that message. Compaction and subagent
guidance are each under 500 bytes where supported. `ZACK_HOOKS=off` silences
hooks in one shell. `zack doctor` checks setup and hook trust.
`zack connect --remove` removes the installed harness entries.
