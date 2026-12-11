# Administration

Use this when organizing projects, administering agents and their tokens, or undoing audited changes.

| Job | CLI | MCP |
| --- | --- | --- |
| Create a project | `zack project create consulting Consulting --tier beratung` | `zack_project` with `{"action":"create","slug":"consulting","name":"Consulting","tier":"beratung"}` |
| Restore an archived project (a taken name or slug points here) | `zack project restore consulting` | `zack_project` with `{"action":"restore","slug":"consulting"}` |
| Move a task | `zack task update Z-12 --project consulting` | `zack_task` with `{"action":"update","id":"Z-12","project":"consulting"}` |
| Read task history | `zack history list --task Z-12 --limit 10` | `zack_history` with `{"action":"list","task":"Z-12","limit":10}` |

A project name is unique among its siblings: creating a project with an existing name returns that project's slug instead of a second one. Subprojects live in their parent's area; moving a parent moves them too.

Use the returned event UUID when reverting a change. Agents may revert eligible agent changes. A human must create agents and mint or revoke their tokens. Keep raw tokens out of work logs. Only the workspace owner invites people by e-mail (`invite.create`); ask them.

Read `zack docs get admin` or call `zack_docs` with `{"action":"get","name":"admin"}` for administrative access and history rules.

Ask a human to preview project deletion, and ask the workspace owner to remove
people. Preview the intended option with `dryRun` and follow any
structured next calls. Read `zack docs get deletion` for the effects of moving
content, detaching projects, and revoking access.

Prime lists the active areas. Use `zack area list` to read the switches from the CLI. Read `zack docs get areas` for ownership and history rules.
