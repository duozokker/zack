# Time tracking

<!-- operations: time client -->

Use a timer for live work, add a completed entry afterward or set a timesheet cell.
Time belongs to a person and can point to a Zack project and task. An agent token
uses its human owner's identity for tracking and records the agent as the author.
Autonomous agent runs have separate wall time in reports.

## In the app

Open **Zeit** in the rail or **Mehr**, or press `g z`. `Shift+T` starts,
stops or asks about the timer from anywhere. Task panels show who tracked time
and let you add an entry.

- **Meine Zeit** has one line for everything: type what you are doing or what
  happened ("2h gestern Angebot Flockentakt", "9 bis 11 Daily") and press Enter;
  a timer runs at once. Under the empty line sit the last six things you
  tracked (pinned first) and your four recent projects, one click starts them;
  while you type, matching tasks, projects and clients appear as rows. The week
  shows hours worked as a plain sum, with holidays and absences named; targets
  and a balance appear only for people whose target hours are set. The day
  lists entries in time order with the gaps and suggestions between them, each
  one fillable. The last open week offers to be handed in. Switch the layout to
  **Raster** (the keyboard grid with copy-week) or **Kalender** (drag on a
  desktop) at the week's right.
- **Team** (owner) approves submitted weeks one card at a time, or all clean
  ones at once, and shows who is tracking what.
- **Abrechnung** (owner) starts with what is open per client. A client shows
  its invoice positions, asks once for a missing address or rate, exports the
  Leistungsnachweis and hands the invoice to an agent as a task. Budgets and
  past invoices follow. Open the gear to manage defaults, customers, rates and
  capacity.
- **Auswertung** groups completed time and exports the active selection.

## Plain German

`time.phrase` reads what a person would say and returns a ready input for
`time.start` (`timer`) or `time.add` (`entry`), plus `action`, a German
`summary` and what is `missing`. It writes nothing. `Angebot Flockentakt`
starts a timer; `seit 9:30 Review` starts one at 9:30; `2h gestern Angebot
Kunde Flockentakt` adds two hours yesterday in the first free gap from nine;
`9 bis 11 Daily und Review` adds today 9 to 11. It understands durations
(`2h`, `1,5 Std`, `90 min`, `1:30`, `eine halbe Stunde`), intervals
(`9 bis 11`, `14-16`), `seit`/`ab`/`um`, days (`heute`, `gestern`, `Montag`,
`letzten Freitag`, `3.12.`), `Z-12`, `#slug` and `nicht abrechenbar`. Other
words are matched against the person's recent entries, their open tasks and
project and client names; the rest becomes the description. Pass `day` for
phrases that name no day. A phrase like `gestern Angebot` returns
`action: null` and `missing: ["Dauer oder Uhrzeit"]`.
The returned `project` carries its `area`, `client` and `billable` default, and
the summary names them ("Timer starten · Töpferei Flockentakt · Brennplan ·
Beratung · abrechenbar"). `choices` lists up to five other readings of the
words (recent work, open tasks, projects found by project or client name), each
with an `input` for the same `time.start` or `time.add` call.
The reading itself is one pure module, `@zack/core/phrase`
(`parseTimePhrase(input, today, language)`), shared by the operation and the
web capture. Its words sit in `phraseWords`, one table per language: `de` is
the default; `en` reads `2h yesterday`, `from 9 to 11`, `since 9`, `half an
hour`, `last Tuesday` and `not billable` with the same grammar (24-hour times,
no am/pm yet). `time.phrase` reads a phrase in whichever language understands
more of it.

## Requests and responses

Pass a local date as `YYYY-MM-DD` or an ISO timestamp with an offset such as
`2026-11-09T09:00:00+01:00`. Date ranges include the final local day. Timestamp
ranges use an exclusive end. Days use the server's `ZACK_TZ`, defaulting to
`Europe/Berlin`. Approval weeks and timesheet grids always start on ISO Monday.
The settings preference `weekStart` is available for other calendar views.

When adding time with today’s local date and a duration, the entry ends at server time
and starts one duration earlier. If that would cross local midnight, specify the start
explicitly. Past dates with a duration start at local midnight. Date plus an explicit
end also starts at local midnight. Explicit start timestamps
always control placement. Report and export grouping accepts one dimension or an array.

Numeric duration inputs represent minutes. Strings can express `1h 30m`, `1:30`, `1:30:45`,
`1,5h` or `90m`. Outputs use integer seconds and integer cents with the workspace
currency. A duration alone still needs a date or start. Supply a start
timestamp when the time of day matters.

`time.list` returns `{ entries, before }`. Pass its non-null cursor back with the
same filters. Set `finishedOnly: true` to skip running timers. Entry views include the person, project, client, task, starting
week, source, ISO interval and duration. `time.start` returns `{ entry, stopped }`
and accepts `favourite` (pinned preset UUID) and `stopDescription` for the previous timer. Send the displayed timer
ID to `time.stop` as `id`, or to `time.start` as `previousId`, to reject stale
actions. An explicit `previousId: null` expects no running timer. `time.status`
returns `{ entry, serverNow, runaway }` with a null entry when idle and a `runaway`
object when a running timer passed the daily cut-off or long-run limit. `time.active` returns
an array of running entry views. `time.split` returns `{ first, second }`.
`task.get` includes completed seconds, running handles and seconds by handle
under `time`. Task cards expose completed `trackedSeconds` and running `timing`.

`time.parse` parses German and English natural dates, times, date ranges and
recurrences (`morgen 14 Uhr`, `fr`, `in 3 Tagen`, `nächste Woche`, `jeden Montag`,
`letzte Woche`) in the workspace time zone (or an explicit `tz` and `now`) and
returns `cleanText` plus the matched date, range or routine recurrence fields.
Pass `locale: "en"` or `"de"` (default `"de"`) to choose the formatted label language;
input accepts both languages from the shared per-language vocabulary table.

`time.week` returns seven dates with seven corresponding values in each row,
day totals, capacity, state and the approval record if one exists. A cell
adjustment retains timers and imported intervals. Setting a cell to zero clears
editable manual time wholly inside the day and returns any fixed time left.
Use `defaultDescription` to fill an empty description for the adjustment.
A positive duration below fixed time, or one that cannot fit a free interval,
returns a conflict. Copying a week without time saves reusable rows. Copying with
time sets nonzero cells to the source totals and rolls back if any cell conflicts.

## Permissions

| Action | Member and their agent | Workspace owner and their agents |
| --- | --- | --- |
| Read entries, active timers, weekly grids and report hours | Workspace | Workspace |
| Change time or submit | Own person, subject to freezes | Any person's entries subject to freezes, submit their own week |
| Read rates, costs, amounts and money exports | Hours only | Yes |
| Audit | Own person | Workspace or one person |
| Approve, reject, reopen, invoice, rerate, import, edit clients or workspace settings | Owner required | Yes |

The read-only MCP endpoint preserves the token holder’s read rights, including rates and amounts for an owner token.

Approval, invoice and lock date freezes apply to every editor, including undo.
Approval freezes times. Invoicing freezes amounts. `time.week` and
`time.audit` return a `revision` of the week's entries; `time.approve` with it
fails if the week changed after the owner looked, so a submitted week edited
since is never approved unseen.
Reopen an approved week, remove the invoice reference, or move the lock date
before editing affected time. An entry crossing into an approved week is frozen
even if it starts in a different week.
Close a running timer before submitting or approving its week. Starting a timer
or adding time never needs a project. When the workspace setting `requireProject`
is on (default off), `time.submit` asks for a project on every entry of the week
instead; `time.bulk_update` fixes them in one step. Week cards expose
`timeWeekId`, `week` and `weekNote` in `inbox.list` with
`includeAllKinds: true`. In the Inbox only a
submitted week waiting for the owner is a blocker: a card with its decision on
it. A returned week, a runaway timer and a budget warning are records, noted
under it with their one action and never counted. History stores grouped
changes, including a task moved to doing with its timer. Undo uses an event UUID
from `history.list`.

## Billing and reports

Entry rates are frozen at creation and timer stop. Billing uses project, then
person, then workspace rate. Cost uses the person's rate. A project change uses
the new billable default unless explicitly overridden. Rerating updates
completed, uninvoiced entries subject to freezes. Choose the currency before recording rates.

Reports return recursive `rows` with `groupBy`, `key`, `label`, metrics and
nested rows, plus `totals`. Date grouping splits at local midnight, including DST
changes. Each entry is rounded once using the client override or workspace step.
Exact is the default. Six or fifteen minutes can round up or to nearest. A range
that clips an entry receives its proportional share of whole-entry rounded seconds
and cents. Cost uses actual seconds. A multi-tag row shares metrics evenly
across tags while the entry count is distinct within each node.
`includeAgentRuns` adds separate `agentSeconds` and `agentRuns.byTask` and `agentRuns.byProject` breakdowns.

The owner overview returns people, projects and clients, with capacity, gap days,
current timers, last activity, budgets, uninvoiced billing and review counts.
When invoicing by date range, split or expand the range if it cuts through a
billable entry. Export first and pass the same selection when marking entries.
`time.invoices` gives owners the complete frozen amount for each invoice reference.

`time.invoice_draft` (owner) gathers what an invoice for one client needs:
client name and address, sender, period (default: oldest open entry to today),
positions per project and rate, totals, `entryIds`, `missing` (`address`,
`rate:<project>`), the `time.export` input for the Leistungsnachweis, the
`time.invoice` call to make with the invoice number and a `revision`. Pass
`ids` instead of a client for the same figures on a selection. It bills one
fixed set:
the entries a hand-off holds, or else the oldest 500 open entries that lie
wholly in the range (`remaining` counts the rest, `boundary` names entries the
range cuts through). A line is billed the way an invoice tool computes it:
hours to two decimals times the rate; each entry's frozen share adds up to the
line, and the Leistungsnachweis of the same entries shows the same amounts.
The server alone computes these figures. `time.invoice` and
`time.invoice_handoff` need the draft's `revision`, which names the entries,
what they record and what each is billed at: if time was added, changed or
rerated since, they refuse and the draft has to be read again. With the
draft's `amountCents` or a hand-off's `claim`, `time.invoice` also refuses
entries without a rate; `time.rerate` may fill a missing rate in an approved
week.

`time.invoice_handoff` (owner) gives the invoice to an agent of an owner: it
creates a task that says what to do but carries no figures, and holds the
entries at the draft's figures, so they cannot be edited, rerated or invoiced
elsewhere. The task stays short whoever hands off, a person or an owner's
agent: its title fits 120 characters (a long client name is shortened there
with "…"), and its body names the client and period in full and points to the
draft. Address, positions and amounts live only on the draft, so no length
limit for task text ever applies to them. A repeat returns the same task. The agent reads the draft, writes
the invoice, then calls `time.invoice` with `ref`, `claim` (the task) and
the draft's `revision`;
`time.uninvoice` with `claim` releases the entries. In the app, "Rechnung an
Agent geben" does the hand-off and "Zurückholen" releases it.

## Audit

Findings contain a kind, severity, person handles, entry UUIDs, task numbers,
an optional date and the measured values.

| Findings | Rule |
| --- | --- |
| `overlap`, `duplicate` | Intersection of at least two minutes between intervals for one person, or identical completed entries |
| `long_entry`, `long_timer`, `long_day` | Completed entry over 10 h, running timer over 12 h, or more than 10 h of distinct intervals on a local day |
| `missing_day`, `low_capacity`, `weekend` | An elapsed workday without time after tracking began, under half of daily capacity, or Saturday/Sunday work |
| `billable_without_description`, `archived_project`, `trashed_task` | Missing billing description or work linked to archived/trashed records |
| `late_change`, `changed_after_approval`, `changed_after_invoice` | Edit more than seven local days after work, or an edit after week approval or invoicing |
| `task_over_weight`, `after_done`, `agent_written` | More than 4 h for easy tasks or 16 h otherwise, work after task completion, or an agent write for a person |

The audit evaluates current entries and approval and invoice records, so deletions or changes that move entries out of scope may no longer appear. German public holidays (for the workspace or person federal state) and recorded absences are deducted from expected capacity so `missing_day` and `low_capacity` do not flag them.

## Reminders, runaway timers, favourites and bulk edits

- **No-timer reminders** (`time.preferences`, `time.preferences_update`): within each person's working hours (default `09:00`–`17:30`), after `reminderAfterMinutes` (default 30) without a running timer or logged entry, `sweep` sends one Web Push (its tap opens Zeit with the last task one click away) and shows a quiet state on the shell timer. It is never an Inbox item. Reminders never fire at night, on weekends, on public holidays or during an absence, and stop at `reminderMaxPerDay` (default 3).
- **Runaway timers** (`time.status`, `time.resolve_runaway`): when a running timer crosses the person's daily `cutoffTime` (default `20:00`) or `longRunMinutes` (default 480), Zack alerts once via an Inbox record (`time_runaway`) and Push and asks the person to `keep`, `cut` (at a chosen timestamp, defaulting to `workEnd` or cut-off) or `discard` — never stopping silently. In the app the same question sits on the running timer and on `Shift+T`.
- **Favourites and recents** (`time.favourites`, `time.favourite_save`, `time.favourite_delete`): pin frequent task/project/description presets and list deduplicated recents; start directly with `time.start({ favourite })`.
- **Bulk edit and delete** (`time.bulk_update`, `time.bulk_delete`): update project, task, billable status, description or tags, or delete multiple entries atomically as one undoable audit event. Every lock (approved week, invoice reference, lock date) is enforced across the whole selection before any row changes.

## Holidays, absences, working-time balance and budgets

- **German public holidays** (`time.holidays`): all 16 federal states (`BW`..`TH`), configured workspace-wide via `time.settings_update({ holidayState })` (default `BE`) and overridable per person via `time.preferences_update({ holidayState })`.
- **Absences and balance** (`time.absence_list`, `time.absence_add`, `time.absence_delete`, `time.balance`): record vacation, sick days or other absences (including half-day single dates). Nobody has target hours until they or the owner set `targetMinutes` per workday with `time.preferences_update`; then `time.week` returns `target` per day and `time.balance` counts against it (`target: true`). Without it, `time.week.target` is `null` and `time.balance` counts against capacity (`actor.dailyCapacityMinutes` or the workspace default) with `target: false`, which clients do not show as a balance. Weekends, state holidays and absences are deducted either way. Members can inspect only their own absences and balance; the owner can inspect everyone.
- **Project budgets** (`project.create`/`project.update` with `budgetMinutes`, owner-only `budgetCents`, `budgetMonthly`; `time.budgets`): track hours and monetary budgets globally or per calendar month (`YYYY-MM`). Owners receive one `time_budget` Inbox warning and Push per threshold at 75 %, 90 % and 100 % for each unit and period.

## Fill a day from activity

`time.suggest_day` proposes entries for a local date from signals Zack already holds: tasks moved, comments written, supervised agent runs and meetings that arrived as sources with start and end times. Suggestions are read-only and are never written as time entries until accepted explicitly with `time.add` and the suggestion's `fingerprint` as `suggestion`: sending it again returns the entry already booked with `existing: true`, and time tracked over the interval in the meantime refuses it. Use `time.suggestion_dismiss` to hide or restore a suggestion by fingerprint. Additional read-only signal sources (calendar events, desktop activity) plug in through `registerSignalProvider` in `packages/core/src/time/signals.ts`.

## Export

The operation returns `fileId`, `name`, `mime`, `size` and `path`, plus
`text` for CSV smaller than 200 kB. Fetch `path` with the same bearer token or
pass `--out` in the CLI. Use `invoiceRef` or `ids` instead of a date range
for an exact set. Invoiced entries use billed seconds and cents captured when
the invoice was marked. Reports with monetary columns require owner access to
download. The operation includes finished time.

- **Detailed** CSV/XLSX starts with Clockify's detailed columns. The email
  column is owner-only, and files containing it require owner access. Zack
  appends task number, invoice, approval state and billed duration when rounding
  changes it.
- **Summary** exports aggregates with optional `groupBy` and defaults to project
  then person. It includes a totals row.
- **Leistungsnachweis** PDF/XLSX includes company and client details, project and
  person sections, actual and billed hours, subtotals, totals and signature lines.
  It defaults to billable entries. Set `showTimes: false` to omit the interval or
  `showAmounts: false` to omit rates and amounts. `ref` prints an invoice number.
  PDF and the German CSV use decimal commas. XLSX stores numeric cells so Excel
  displays decimal separators according to the reader's locale.

## Clockify migration

1. Set `CLOCKIFY_API_KEY` privately. Set `CLOCKIFY_API_URL` for a regional host
   if needed. Run `zack import clockify --fetch-to ./import/clockify`.
   Responses are saved as they arrive. Re-run the same command to resume. For
   fresh data, fetch into a new directory.
2. Run `zack import clockify ./import/clockify --dry-run` with a Zack owner token.
   Review the counts and matches. Clockify clients match by name, projects by
   slug mapping or case-insensitive name, and people by sign-in email.
3. For manual mapping, pass `--map mapping.json`. Use `"currencies": {"USD": "EUR"}`
   only when Clockify’s USD label actually means EUR. It keeps amounts unchanged and
   appears in the dry-run plan. For genuinely different currencies, set the appropriate
   workspace currency before importing or normalize amounts yourself. Matching existing
   projects preserves Zack’s billable default and hourly rate. The plan flags multiple
   Clockify projects resolving to one Zack project. Create separate Zack projects and
   map Clockify IDs explicitly to keep them distinct. Duplicate names, archived
   projects, unused projects or clients, weak slugs and accounts with fewer
   than three entries or no valid email appear in the plan with reasons.
   Project name and tier overrides apply when creating a project. Use client null
   to detach a project from its Clockify client. A skipped client leaves newly
   imported projects without one and preserves existing Zack project links.
   A skipped project or person skips their entries. Map people without valid
   email to an existing human or explicitly skip them before applying.
   Zack assigns project colours. Example configuration:

   ```json
   {
     "currencies": { "USD": "EUR" },
     "projects": {
       "office-planning-id": { "name": "Office Planning", "tier": "beratung", "client": null },
       "keep-separate-id": "existing-zack-slug",
       "archived-empty-id": { "skip": true }
     },
     "people": { "clockify-user-id": "existing-person-handle", "team-id": { "skip": true } },
     "clients": { "internal-id": { "skip": true } }
   }
   ```

4. Repeat without `--dry-run`. Entries use stable Clockify references. An
   unchanged upstream record preserves local edits. Changed frozen records appear
   in the conflict list for review. New people appear with
   `signedIn: false` until their allowed email signs in. Task names and types
   are carried as tags. Timers at least 24 hours old and conflicts with a
   running timer are reported as skipped.
5. Keep the event IDs from the result. Undo the whole import using
   `time.import_revert` with those IDs in the order returned. Preview with
   `--dry-run`. Edited time entries must be restored before undo can proceed.
   Independently used or changed people, clients and projects are kept.
   See the [deletion guide](deletion.md) for frozen-time and dependency rules.

When adding a manual entry, check its overlap warnings. They name conflicting
entry IDs and intervals. Zack records the requested interval without moving time.
Audit accepts tasks or projects as one reference or a list. A filtered audit
returns findings tied to those entries and preserves cross-entry comparisons.

## Worked requests

Pass exactly one of date and start and exactly one of end and duration. For
example, POST `/api/v1/op/time.add` with `{"project":"consulting","start":"2026-11-09T09:00:00+01:00","end":"2026-11-09T10:30:00+01:00","description":"Reviewed the export"}`.
A report can take a single groupBy dimension or an array.

Time listing defaults to your human identity. Pass a specific actor handle to
filter by person. Use actor "*" for the whole team. This requires a human
credential or an agent owned by the workspace owner. Use the same actor
filter when following the before cursor.

Read `zack docs get time-examples` for CLI, REST and MCP examples. Use the
operation filter in the operation reference for exact schemas.
