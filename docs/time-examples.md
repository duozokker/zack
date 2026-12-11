# Time operation examples

Send the JSON body with `Content-Type: application/json` and
`Authorization: Bearer $ZACK_TOKEN` to the REST endpoint shown. For MCP, the
examples give the tool name and its `arguments`. Use `zack docs get operations`
or `zack_docs` with `name: operations` for the registry's full live schemas.
Use the REST inputs with the matching operation in [Code Mode](code-mode.md)
for administration, billing, and migration examples.

### `time.start`

If project tracking is required, use a task that belongs to a project or start with a project slug.

- CLI `zack time start Z-12`
- REST `POST /api/v1/op/time.start` with `{"task":"Z-12"}`
- MCP `zack_time` with `{"action":"start","task":"Z-12"}`

### `time.stop`

- CLI `zack time stop --description "Reviewed the patch"`
- REST `POST /api/v1/op/time.stop` with `{"description":"Reviewed the patch"}`
- MCP `zack_time` with `{"action":"stop","description":"Reviewed the patch"}`

### `time.status`

- CLI `zack time status`
- REST `POST /api/v1/op/time.status` with `{}`
- MCP `zack_time` with `{"action":"status"}`

### `time.active`

- CLI `zack time active`
- REST `POST /api/v1/op/time.active` with `{}`
- MCP `zack_time` with `{"action":"active"}`

### `time.add`

- CLI `zack time add --date 2026-11-09 --project consulting --duration 1:30`
- REST `POST /api/v1/op/time.add` with `{"date":"2026-11-09","project":"consulting","duration":"1:30"}`
- MCP `zack_time` with `{"action":"add","date":"2026-11-09","project":"consulting","duration":"1:30"}`

### `time.update`

- CLI `zack time update 730c3964-72e8-47d7-af09-6d506f6e8dde --billable`
- REST `POST /api/v1/op/time.update` with `{"id":"730c3964-72e8-47d7-af09-6d506f6e8dde","billable":true}`
- MCP `zack_time` with `{"action":"update","id":"730c3964-72e8-47d7-af09-6d506f6e8dde","billable":true}`

### `time.delete`

- CLI `zack time delete 730c3964-72e8-47d7-af09-6d506f6e8dde`
- REST `POST /api/v1/op/time.delete` with `{"id":"730c3964-72e8-47d7-af09-6d506f6e8dde"}`
- MCP `zack_time` with `{"action":"delete","id":"730c3964-72e8-47d7-af09-6d506f6e8dde"}`

### `time.split`

- CLI `zack time split 730c3964-72e8-47d7-af09-6d506f6e8dde 2026-11-09T10:00:00+01:00`
- REST `POST /api/v1/op/time.split` with `{"id":"730c3964-72e8-47d7-af09-6d506f6e8dde","at":"2026-11-09T10:00:00+01:00"}`
- MCP `zack_time` with `{"action":"split","id":"730c3964-72e8-47d7-af09-6d506f6e8dde","at":"2026-11-09T10:00:00+01:00"}`

### `time.list`

- CLI `zack time list --from 2026-11-09 --to 2026-11-15`
- REST `POST /api/v1/op/time.list` with `{"from":"2026-11-09","to":"2026-11-15"}`
- MCP `zack_time` with `{"action":"list","from":"2026-11-09","to":"2026-11-15"}`

### `time.week`

- CLI `zack time week 2026-11-09`
- REST `POST /api/v1/op/time.week` with `{"week":"2026-11-09"}`
- MCP `zack_time` with `{"action":"week","week":"2026-11-09"}`

### `time.set`

- CLI `zack time set 2026-11-09 consulting 90`
- REST `POST /api/v1/op/time.set` with `{"date":"2026-11-09","project":"consulting","duration":90}`
- MCP `zack_time` with `{"action":"set","date":"2026-11-09","project":"consulting","duration":"90m"}`

### `time.copy_week`

- CLI `zack time copy_week 2026-11-02 2026-11-09`
- REST `POST /api/v1/op/time.copy_week` with `{"from":"2026-11-02","to":"2026-11-09"}`
- MCP `zack_time` with `{"action":"copy_week","from":"2026-11-02","to":"2026-11-09"}`

### `time.report`

- CLI `zack time report --from 2026-11-09 --to 2026-11-15 --group-by project --group-by person`
- REST `POST /api/v1/op/time.report` with `{"from":"2026-11-09","to":"2026-11-15","groupBy":["project","person"]}`
- MCP `zack_time` with `{"action":"report","from":"2026-11-09","to":"2026-11-15","groupBy":["project","person"]}`

### `time.overview`

- CLI `zack time overview --from 2026-11-09 --to 2026-11-15`
- REST `POST /api/v1/op/time.overview` with `{"from":"2026-11-09","to":"2026-11-15"}`

### `time.audit`

- CLI `zack time audit --from 2026-11-09 --to 2026-11-15`
- REST `POST /api/v1/op/time.audit` with `{"from":"2026-11-09","to":"2026-11-15"}`
- MCP `zack_time` with `{"action":"audit","from":"2026-11-09","to":"2026-11-15"}`

### `time.submit`

- CLI `zack time submit 2026-11-09`
- REST `POST /api/v1/op/time.submit` with `{"week":"2026-11-09"}`
- MCP `zack_time` with `{"action":"submit","week":"2026-11-09"}`

### `time.approve`

- CLI `zack time approve alex 2026-11-09`
- REST `POST /api/v1/op/time.approve` with `{"actor":"alex","week":"2026-11-09"}`

### `time.reject`

- CLI `zack time reject alex 2026-11-09 --note "Please add descriptions"`
- REST `POST /api/v1/op/time.reject` with `{"actor":"alex","week":"2026-11-09","note":"Please add descriptions"}`

### `time.reopen`

- CLI `zack time reopen alex 2026-11-09`
- REST `POST /api/v1/op/time.reopen` with `{"actor":"alex","week":"2026-11-09"}`

### `time.invoice`

First read the figures and their `revision` with `zack time invoice_draft --ids 730c3964-72e8-47d7-af09-6d506f6e8dde`.

- CLI `zack time invoice INV-42 --ids 730c3964-72e8-47d7-af09-6d506f6e8dde --revision 3f2a9c1b7d4e6a05`
- REST `POST /api/v1/op/time.invoice` with `{"ref":"INV-42","ids":["730c3964-72e8-47d7-af09-6d506f6e8dde"],"revision":"3f2a9c1b7d4e6a05"}`

### `time.uninvoice`

- CLI `zack time uninvoice INV-42`
- REST `POST /api/v1/op/time.uninvoice` with `{"ref":"INV-42"}`

### `time.rerate`

- CLI `zack time rerate --from 2026-11-09 --to 2026-11-15 --project consulting`
- REST `POST /api/v1/op/time.rerate` with `{"from":"2026-11-09","to":"2026-11-15","project":"consulting"}`

### `time.export`

- CLI `zack time export --kind leistungsnachweis --format pdf --from 2026-11-09 --to 2026-11-15 --ref INV-42 --out proof.pdf`
- REST `POST /api/v1/op/time.export` with `{"from":"2026-11-09","to":"2026-11-15","kind":"leistungsnachweis","format":"pdf","ref":"INV-42"}`

### `time.settings`

- CLI `zack time settings`
- REST `POST /api/v1/op/time.settings` with `{}`
- MCP `zack_time` with `{"action":"settings"}`

### `time.settings_update`

- CLI `zack time settings_update --rounding-minutes 6 --holiday-state BY`
- REST `POST /api/v1/op/time.settings_update` with `{"roundingMinutes":6,"holidayState":"BY"}`

### `time.preferences`

- CLI `zack time preferences`
- REST `POST /api/v1/op/time.preferences` with `{}`

### `time.preferences_update`

- CLI `zack time preferences_update --work-start 09:00 --work-end 17:30 --reminder-after-minutes 30 --cutoff-time 20:00`
- REST `POST /api/v1/op/time.preferences_update` with `{"workStart":"09:00","workEnd":"17:30","reminderAfterMinutes":30,"cutoffTime":"20:00"}`

### `time.resolve_runaway`

- CLI `zack time resolve_runaway cut --end 2026-11-09T18:00:00+01:00`
- REST `POST /api/v1/op/time.resolve_runaway` with `{"decision":"cut","end":"2026-11-09T18:00:00+01:00"}`

### `time.favourites`

- CLI `zack time favourites`
- REST `POST /api/v1/op/time.favourites` with `{}`

### `time.favourite_save`

- CLI `zack time favourite_save --task Z-12 --description "Daily triage"`
- REST `POST /api/v1/op/time.favourite_save` with `{"task":"Z-12","description":"Daily triage"}`

### `time.favourite_delete`

- CLI `zack time favourite_delete 730c3964-72e8-47d7-af09-6d506f6e8dde`
- REST `POST /api/v1/op/time.favourite_delete` with `{"id":"730c3964-72e8-47d7-af09-6d506f6e8dde"}`

### `time.bulk_update`

- CLI `zack time bulk_update --ids 730c3964-72e8-47d7-af09-6d506f6e8dde --billable`
- REST `POST /api/v1/op/time.bulk_update` with `{"ids":["730c3964-72e8-47d7-af09-6d506f6e8dde"],"billable":true}`

### `time.bulk_delete`

- CLI `zack time bulk_delete --ids 730c3964-72e8-47d7-af09-6d506f6e8dde --dry-run`
- REST `POST /api/v1/op/time.bulk_delete` with `{"ids":["730c3964-72e8-47d7-af09-6d506f6e8dde"],"dryRun":true}`

### `time.holidays`

- CLI `zack time holidays --year 2026 --state BY`
- REST `POST /api/v1/op/time.holidays` with `{"year":2026,"state":"BY"}`

### `time.absence_list`

- CLI `zack time absence_list --from 2026-11-01 --to 2026-11-30`
- REST `POST /api/v1/op/time.absence_list` with `{"from":"2026-11-01","to":"2026-11-30"}`

### `time.absence_add`

- CLI `zack time absence_add vacation 2026-11-12 2026-11-13`
- REST `POST /api/v1/op/time.absence_add` with `{"kind":"vacation","from":"2026-11-12","to":"2026-11-13"}`

### `time.absence_delete`

- CLI `zack time absence_delete 730c3964-72e8-47d7-af09-6d506f6e8dde`
- REST `POST /api/v1/op/time.absence_delete` with `{"id":"730c3964-72e8-47d7-af09-6d506f6e8dde"}`

### `time.balance`

- CLI `zack time balance --from 2026-11-01 --to 2026-11-30`
- REST `POST /api/v1/op/time.balance` with `{"from":"2026-11-01","to":"2026-11-30"}`

### `time.budgets`

- CLI `zack time budgets --project consulting`
- REST `POST /api/v1/op/time.budgets` with `{"project":"consulting"}`

### `time.suggest_day`

- CLI `zack time suggest_day 2026-11-09`
- REST `POST /api/v1/op/time.suggest_day` with `{"date":"2026-11-09"}`

### `time.suggestion_dismiss`

- CLI `zack time suggestion_dismiss 2026-11-09 meeting:730c3964-72e8-47d7-af09-6d506f6e8dde`
- REST `POST /api/v1/op/time.suggestion_dismiss` with `{"date":"2026-11-09","fingerprint":"meeting:730c3964-72e8-47d7-af09-6d506f6e8dde"}`

### `time.import`

- CLI `zack time import --input '{"dryRun":true,"people":[{"id":"u1","name":"Alex","email":"alex@example.test"}]}'`
- REST `POST /api/v1/op/time.import` with `{"dryRun":true,"people":[{"id":"u1","name":"Alex","email":"alex@example.test"}]}`

### `time.import_revert`

- CLI `zack time import_revert --events 730c3964-72e8-47d7-af09-6d506f6e8dde`
- REST `POST /api/v1/op/time.import_revert` with `{"events":["730c3964-72e8-47d7-af09-6d506f6e8dde"]}`

### `client.list`

- CLI `zack client list`
- REST `POST /api/v1/op/client.list` with `{}`

### `client.create`

- CLI `zack client create "Example Client" --address "10 Example Street"`
- REST `POST /api/v1/op/client.create` with `{"name":"Example Client","address":"10 Example Street"}`

### `client.update`

- CLI `zack client update "Example Client" --rounding-minutes 6`
- REST `POST /api/v1/op/client.update` with `{"client":"Example Client","roundingMinutes":6}`

### `client.archive`

- CLI `zack client archive "Example Client"`
- REST `POST /api/v1/op/client.archive` with `{"client":"Example Client"}`

### `project.create`

- CLI `zack project create consulting Consulting --tier beratung --client "Example Client" --billable`
- REST `POST /api/v1/op/project.create` with `{"slug":"consulting","name":"Consulting","tier":"beratung","client":"Example Client","billable":true}`
- MCP `zack_project` with `{"action":"create","slug":"consulting","name":"Consulting","tier":"beratung","client":"Example Client","billable":true}`

### `project.update`

- CLI `zack project update consulting --hourly-rate-cents 12000 --budget-minutes 4800`
- REST `POST /api/v1/op/project.update` with `{"slug":"consulting","hourlyRateCents":12000,"budgetMinutes":4800}`
- MCP `zack_project` with `{"action":"update","slug":"consulting","hourlyRateCents":12000,"budgetMinutes":4800}`

### `project.get`

- CLI `zack project get consulting`
- REST `POST /api/v1/op/project.get` with `{"slug":"consulting"}`
- MCP `zack_project` with `{"action":"get","slug":"consulting"}`

### `project.list`

- CLI `zack project list`
- REST `POST /api/v1/op/project.list` with `{}`
- MCP `zack_project` with `{"action":"list"}`

### `actor.update`

- CLI `zack actor update alex --daily-capacity-minutes 420`
- REST `POST /api/v1/op/actor.update` with `{"handle":"alex","dailyCapacityMinutes":420}`

### `docs.list`

- CLI `zack docs list`
- REST `POST /api/v1/op/docs.list` with `{}`
- MCP `zack_docs` with `{"action":"list"}`

### `docs.get`

- CLI `zack docs get time`
- REST `POST /api/v1/op/docs.get` with `{"name":"time"}`
- MCP `zack_docs` with `{"action":"get","name":"time"}`
