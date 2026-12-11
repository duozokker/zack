# Workspace areas

Open **Einstellungen** (Settings) → **Bereiche** (Areas) in Zack. An owner can switch each area for
the whole workspace. The switches describe what they hide. Changes appear in
**Verlauf** (History) and an owner can undo them there. Zeit can be switched off after
its running timers stop. Turning an area off keeps its records and relationships. Turning it back on restores access.

| Area ID | What it adds |
| --- | --- |
| `time` | Zeit, including timers, timesheets, clients, reports and billing |
| `ideas` | Ideen, including votes, experiments, evidence and playbooks |
| `asse` | Asse, connections and wins |
| `wiki` | Wiki documents and their versions |
| `runner` | Agent-Ausführung, including dispatch and execution history |
| `slack` | Slack chat, Inbox delivery and scheduled digests |

Tasks, Inbox, projects, people, agents, history, search and task capture
(including transcripts and voice memos) are core. A change to a core record
that would modify a disabled area’s dependent records requires enabling that
area first. Access revocation leaves hidden assignments and Inbox cards in
place. Search, Inbox and history use the area of each record and its
references. Routine suggestions without optional-area references are core. Closing an area does not cancel
external processes that are already running on another machine.

Recurring tasks belong to core as `routine.*`. Manage them from **Heute** (Today) → **Routinen** (Routines).

Available areas group operations by feature. Enable an optional area in settings
to use its operations.

| Area | Operation namespaces |
| --- | --- |
| Zeit | `time`, `client` |
| Ideen | `idea`, `assumption`, `experiment`, `evidence`, `playbook` |
| Asse | `asset`, `link`, `win` |
| Wiki | `doc` |
| Agent-Ausführung | `run`, `worker`, and run-task approvals within `request` |
| Slack | Slack integration jobs and delivery |
| Privat | `privat`, `private` |
| Meetings | `meeting` |
| Hub | `hub` |
| Profil und Bibliothek | `profile`, `library` |
| Schlüssel | `key` |

Requests, handoffs and their credential delivery are core. Run-task approvals
require Agent-Ausführung. `connection` belongs to core agent setup.

## New installations

Existing workspaces keep their areas enabled. The owner gets one Inbox card
with a recommendation to keep Zeit, Wiki, Ideen and Agent-Ausführung on.
New workspaces start with core, Wiki, and agent execution. The initial owner can choose areas under **Bereiche anpassen** (Customize areas) during first
run, or change them any time in settings. Self-hosters can set a comma-separated
`ZACK_DEFAULT_AREAS` when provisioning the first owner, for example
`ZACK_DEFAULT_AREAS=time,wiki,runner`. An omitted variable enables Wiki and
agent execution. An explicitly empty value enables core only.

## Operations and tools

- `area.list {}` reports the current switches and the labels used by the apps.
- `area.set {"area":"time","enabled":true}` changes one switch. It requires a human owner.
- `history.revert {"id":"<event id>"}` reverses a switch. It has the same owner check.

Disabled area calls return code `area_disabled` (HTTP 403 on REST). Discover
available operations via `GET /api/v1/ops`, `docs.get` with `name=operations`,
or MCP `tools/list`. The stdio MCP server sends a tool-list change notification
after a switch changes. An installed agent skill can refresh its references
with `zack skills update`. The workspace's switches apply to every caller. Prime
lists active areas. Area management operations are available on REST and CLI.

Each new operation namespace must be assigned in `area-definitions.ts`.
Cross-area reads and jobs check their respective areas at runtime.
