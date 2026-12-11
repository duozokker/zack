# Asse

<!-- operations: asset link win routine -->

Open **Asse** (Aces) with `G S`. The overview shows product progress, recent and pinned proof, stronger relationships and active routines. **Erfolg festhalten** (Record a win) takes one line and Enter. It is also available from the command palette.

- **Produkt** covers a product or a reusable component. Its states are `aktiv`, `läuft von selbst`, `geparkt` and `eingestellt`. A linked project shows the product, its latest measurement and its newest proof. Measurements are dated and can use any label. Trends compare consecutive measurements with the same label.
- **Kontakt** covers a person or organisation. Record how you know them, what they can help with and when you last spoke. **Sicherheit** is the strength and reliability of the relationship.
- **Hebel** covers a path to reach or revenue. Record its expected effect. Its states are `idee`, `läuft`, `automatisiert` and `beendet`. The matrix places high-value, low-effort levers at the upper left.
- Each Ace has a title, optional one-line summary, Markdown notes and tags. **Wert** (Value), **Aufwand** (Effort) and **Sicherheit** (Confidence) range from 1 to 5 and default to 3. Use a high effort score for expensive work.
- **Verbindung** joins two records under a label like “öffnet die Tür” and an optional note. Use `asset:<UUID>`, `project:<slug>` or `idea:<UUID>`. The map also shows ideas from Ideen. On desktop, draw a connection between map nodes. **Verbinden mit …** (Connect to …) also works by keyboard and touch.
- **Erfolg** is a dated, attributable proof point. Pin key evidence. Use `zahlender-kunde`, `lob`, `launch`, `abschluss`, `zahl` or `meilenstein`. A transcript can offer successes with a supporting quote. The uploader can approve or dismiss each in the Inbox.

## Routines

Set the task title and body, project, assignee, weight and Berlin time. Weekdays use ISO numbering (Monday 1 through Sunday 7). The default is daily. `everyWeeks` repeats the selected weekdays relative to the Monday of the creation week. Editing the cadence starts a new anchor week. Resuming preserves the anchor and schedules future slots.

The minute sweep considers the latest elapsed slot after creation or resumption. It records that slot once, even when two sweeps overlap. Undoing a scheduled run keeps its slot consumed. During the spring jump, a time inside the gap moves forward one hour. In autumn, a repeated time runs at its first occurrence. An open task from the same routine produces a skipped run. Drafts, review, backlog and in-progress tasks all count as open. **Jetzt ausführen** (Run now) triggers a separate manual run and uses the same open-task check. Run counts include skipped runs. The evidence line shows the latest comment from the task assignee, when available.

An easy routine assigned to an agent can dispatch through the existing runner when the schedule and template carry human provenance. Its project must be mapped in the runner. A routine with agent-written template text creates drafts for approval. A human can replace inferred title and body text independently. Each field keeps its provenance until its text changes. Agent edits to another actor’s routine become suggestions for review. Approval of an agent-written template keeps its provenance.

## Operations

Use `zack_asset` for products, contacts and levers, `zack_link` for connections,
`zack_win` for dated proof, and `zack_routine` for recurring tasks. See the
[Asse skill reference](agents/skill/references/asse.md) for executable examples.
Get exact inputs from the operations reference and select the asset, link,
win or routine namespace.

`asset.get` returns the asset, links, wins, routines, associated project tasks and metrics.
Use `search` for Asse and Erfolge and `prime` for the agent session entry point.
Agent-written portfolio text is marked. Updates to protected text return a suggestion ID
for the agent’s owner. The recipient uses `suggestion.apply` or `suggestion.dismiss`.
Find changes with `history.list` and undo them with `history.revert` using the event ID.
