# Time

Use this when logging manual work for your human owner, investigating a missing entry, or preparing a timesheet.

| Job | CLI | MCP or Code Mode |
| --- | --- | --- |
| Start a timer on a project task | `zack time start Z-12` | `zack_time` with `{"action":"start","task":"Z-12"}` |
| Stop it | `zack time stop --description "Verify timer workflow"` | `zack_time` with `{"action":"stop","description":"Verify timer workflow"}` |
| Turn what a person said into an entry | `zack time phrase "2h gestern Angebot Flockentakt"` | Code Mode `zack.time.phrase({text: "2h gestern Angebot Flockentakt"})` |
| Log manual work | `zack time add --date 2026-11-09 --project consulting --duration "1h 30m" --description "Verify the export"` | `zack_time` with `{"action":"add","date":"2026-11-09","project":"consulting","duration":"1h 30m","description":"Verify the export"}` |
| Audit a week | `zack time audit --from 2026-11-09 --to 2026-11-15` | `zack_time` with `{"action":"audit","from":"2026-11-09","to":"2026-11-15"}` |
| Submit it | `zack time submit 2026-11-09` | `zack_time` with `{"action":"submit","week":"2026-11-09"}` |
| Check favourites & recents | `zack time favourites` | Code Mode `zack.time.favourites()` |
| Resolve a runaway timer | `zack time resolve_runaway cut --end 2026-11-09T18:00:00+01:00` | Code Mode `zack.time.resolve_runaway({decision: "cut", end: "2026-11-09T18:00:00+01:00"})` |
| Bulk edit entries | `zack time bulk_update --ids 730c3964-72e8-47d7-af09-6d506f6e8dde --billable` | Code Mode `zack.time.bulk_update({ids: ["730c3964-72e8-47d7-af09-6d506f6e8dde"], billable: true})` |
| Record vacation / sick day | `zack time absence_add vacation 2026-11-12 2026-11-13` | Code Mode `zack.time.absence_add({kind: "vacation", from: "2026-11-12", to: "2026-11-13"})` |
| Check balance & budgets | `zack time balance --from 2026-11-01 --to 2026-11-30` | Code Mode `zack.time.balance({from: "2026-11-01", to: "2026-11-30"})` |
| Prepare an invoice for a client | `zack time invoice_draft "Töpferei Flockentakt"` | Code Mode `zack.time.invoice_draft({client: "Töpferei Flockentakt"})` |
| Suggest entries for a day | `zack time suggest_day 2026-11-09` | Code Mode `zack.time.suggest_day({date: "2026-11-09"})` |

`time.phrase` writes nothing: pass its `entry` to `time.add` or its `timer` to `time.start` when `action` is set; otherwise ask for what `missing` names. Its `choices` are other readings, each with a ready `input`.

To write an invoice, read `time.invoice_draft`, ask the owner for anything in `missing`, attach the Leistungsnachweis from `time.export` with the draft's `export.input`, and after the invoice exists call `time.invoice` with its number and the rest of the draft's `afterwards.input` (the `claim` of an invoice task handed to you, or the `entryIds` with `amountCents`, and always its `revision`). If the call says the entries changed, read the draft again and write the invoice from its new figures.

Substitute your actual task, project slug, work description, and dates. Use a Monday for the week. Stop any running timer within the week before submitting. Ask the workspace owner to reopen approved weeks or resolve invoice and date locks. Never write entries from `time.suggest_day` without human confirmation; when accepting one, pass its `fingerprint` as `suggestion` to `time.add`. Track an autonomous agent run through the run workflow. Use the report’s `includeAgentRuns` field to include its wall time.

Read `zack docs get time` or call `zack_docs` with `{"action":"get","name":"time"}` for the time model, or fetch time-examples for corrections, reports and downloads.

Preview removal of an entry you recorded with
`zack time delete 730c3964-72e8-47d7-af09-6d506f6e8dde --dry-run`.
Ask the owner to resolve protection before retrying. Keep Clockify batch
event IDs in the order returned so the owner can preview import undo.
