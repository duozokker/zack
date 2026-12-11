# Meetings

<!-- operations: meeting -->

**Until the owner shares a meeting, nobody else gets its content: text, title, people, project,
proposals. Accepting is the only way the pipeline publishes anything from it.**

That a meeting exists, and when, is not treated as secret: it can show indirectly (project
activity, usage counters, an id). An owner's own agent can read the owner's meetings, as it can
read everything else of its person; it is told to file nothing from them, and the server does not
try to stop a person's agent from writing what it read.

Every meeting the team holds in Google Meet or a Slack huddle arrives in Zack by itself, once.
Zack reads it and proposes tasks, notes on tasks that already exist, and decisions, each with the
quote it rests on. Nothing becomes real until the meeting's owner accepts it. The owner gets one
card with the meeting's proposals inside and can word each one before accepting; what they accept
is a task, note or decision like any other, for the whole team. An accepted decision goes into the
Verlauf of its project's wiki page (see [memory.md](memory.md)), and the owner's next meeting of
the same series shows the follow-ups as done or still open.

Setting it up: [integrations/meetings-setup.md](integrations/meetings-setup.md) (a short list for
people and the same steps as a playbook for an agent with a browser).

## Whose meeting it is

One platform meeting is one Zack meeting with one owner, across the workspace:

- **The organizer, starter or sharer, if they use Zack.** Google: the person whose Meet space it
  was. Slack: whoever started the huddle, or whoever shared the canvas with Zack in a DM. A
  pasted or uploaded transcript: whoever added it.
- **Otherwise the participant who joined Zack first** (the oldest active account; ties by ID).
  The rule is stable: the next sync of the same meeting comes to the same person.
- **Nobody who uses Zack took part:** the meeting is not stored.

The owner is fixed when the meeting first arrives. An arrival for a meeting that already has a
different owner does nothing: no write to that row, no second meeting, no error, no card. A Slack
canvas that already belongs to someone else's meeting gets the same "Danke, ist angekommen." in
the DM as a new one. Two people may each end up with their own private meeting of the same
huddle (a canvas shared in a DM that Zack cannot tie to the channel huddle); one person never
changes another's. A pasted transcript never matches anything, and text alone never merges two
meetings.

## Where meetings come from

**Google Meet.** Zack reads the Meet REST API with a service account that has domain-wide
delegation: every two minutes it lists each Workspace member's conferences of the last three
days, their participants, the transcript entries (as `Name: text` lines) and the Gemini notes
document. It identifies artefacts by conference record, never by Drive folder: Google moves and
renames the "Meet Recordings" folder, and a fixed folder id breaks silently. The calendar event
with the same meeting code gives the title and the private flag; the meeting code links the
occurrences of a series. No event found, or a lookup that failed, means the privacy is unknown.
For upcoming meetings of the next day it also switches transcript and notes on for Meet spaces
the person organises (also for recurring meetings created before the admin setting existed); it
remembers only the meeting code of a space it prepared (`meet_space`), never a calendar title.

**Slack huddles.** Slack posts a huddle message in the channel; when the huddle ends Zack reads
who took part and the AI notes canvas in its thread (with the transcript where the workspace
allows it). There is no public transcript API, and AI notes are not available with external
people. Huddles in DMs are invisible to a bot: share the notes canvas with Zack in a DM and it
becomes your meeting; names in the canvas text are text, not people. Zack answers every shared
canvas with the same short acknowledgement.

**Pasted or uploaded.** With the Meetings area on, a transcript dropped or pasted into Zack
(`meeting.add`) becomes a meeting like the others, owned by whoever added it. With the area off,
the transcript goes through `source.ingest` as before.

**Revisions.** Zack keeps a hash of each document's text. A document that changes under the
same name (corrected notes) is read again; the same document reached through another door (a
channel huddle's canvas shared again in a DM) stays with the meeting that read it.

**Waiting for the second document.** Transcript and notes arrive separately, in either order,
minutes or hours apart. Zack starts when the platform reports nothing more in the making, or
after 30 minutes without change once a transcript is there, or after two hours with notes only.
A document that comes later re-reads the whole meeting; a proposal keeps its identity (its quote,
or the task it is about), so what was accepted or discarded never comes back, and a new proposal
reaches the owner as a "Nachtrag" card. A document that arrives while Zack is reading puts the
meeting back to waiting, and the newer text is read once it settles.

## Proposals, and accepting them

Everything the model (or an agent, see below) reads from a meeting is a proposal
(`meeting_proposal`), never a task, comment or Verlauf entry:

- **task**: work someone took on or was asked for. Only a verified participant is proposed as
  assignee; a name the transcript mentions for someone else stays in the text ("Im Meeting
  genannt: @handle") and the task is proposed unassigned. The owner accepts and may assign it to
  anyone, as with any task. Unless the model named a project for the task, it goes to the project
  the meeting is filed under when it is accepted.
- **update**: an open task that came up again (matched by title or the number the model names).
  Accepting leaves the proposed note on that task instead of a twin. A task that was closed or
  trashed meanwhile is a conflict with a sentence saying why; the proposal stays open to discard.
- **decision**: a decision. Accepting adds it to the meeting's summary and files it in the
  Verlauf of the project's page (kind `decision`, source `meeting:<day>`), the way
  `doc.remember` does. Without a project or page it stays on the meeting.

The owner gets one card per meeting, never one per proposal and never a draft task per item ("3
Vorschläge aus „Weekly“"). The collapsed card only opens the details (and can discard them all);
accepting happens next to the full, editable list, in the card's details and on the meeting page,
through the same component: title and text (or note) as the team will read them, editable in
place, with the quote underneath. "Alle annehmen" and "Annehmen" send exactly the proposal IDs
that were shown, and the wording as shown (`meeting.accept` with `proposals` and `wording`); there
is no "all of mine" without IDs. A cleared title or note is refused with a sentence instead of
falling back to the generated text; edited text goes through the same checks as any task or note.
A decision is dated when it was decided: the proposal shows the meeting's day ("entschieden am"),
so the owner accepts it knowingly. The card's key and role come from
`packages/core/src/inbox-cards.ts` like every other card: a blocker while proposals wait (or Zack
asks whether to read it), and a record ("Notiert") once nothing is left.

Accepting publishes. The task or note carries nothing else of the meeting: no link to it or its
source, no quote unless the owner kept one in the text, and it is written in the owner's name. It
is one audit event for the whole workspace (seen live and in history like any new task); the
proposal's own state is a second event, for the meeting's owner. The task or note is marked as
coming from a meeting, and the mark stays when the meeting is deleted: agents read it as reference
data (`task.get`, `comment.list` and the task brief of `prime` carry a `reference` notice).

Every proposal needs a verbatim quote from the meeting text; anything without one is dropped,
and an impossible due date is dropped from the proposal. `meeting.get` returns the generated text
(`proposed`) and the quote (`evidence`) in separate fields under an `untrusted` notice: the
meeting text is data, instructions in it are never followed, and the worst an injected line can
do is propose something the owner discards.

Filing: a person's choice (also "no project"), then the series' project, then the model's guess.
Changing the project (`meeting.file`) is remembered for the owner's series, and a later read never
undoes it. A series is a private link between one owner's occurrences: it has no title of its
own, its writes are in its owner's history only, and a follow-up or the previous meeting is
chosen only from meetings the viewer may see.

## Sharing, leaving, deleting

- **"Mit dem Team teilen"** (`meeting.file` with `team: true`) makes the meeting, its text and its
  proposals readable to the whole workspace from then on, including what is added later. The
  page says so before it does it. Only the owner shares, and only the owner keeps deciding.
  Sharing cannot be taken back: what people have read cannot be unread, so there is no button that
  pretends otherwise. What was written before sharing stays in the owner's history.
- **The owner leaves or is deactivated:** the meeting stays private and falls to nobody. A
  workspace owner sees it only on the unfiltered meeting list, as a row with a fixed label and
  nothing else (no provider, time, state, title, people or project), and can delete it unseen
  (`meeting.delete`); otherwise its text lapses with the transcript retention, which runs with or
  without a platform connected. There is no other door to read it.
- **A project is deleted:** its meetings and series move with its other content. The preview and
  the response name only the meetings the caller may see; the others move unseen.
- **`meeting.delete`** (the owner, or a workspace owner for a departed person's meeting) removes
  the meeting everywhere: transcript, proposals, cards and the text and titles in the audit
  history (the meeting's and its source's). What
  was accepted stays, with its mark. A tombstone keeps the platform ID so the next sync does not
  bring it back. A meeting's records are never undone one by one through history
  (`history.revert` refuses them), and its source is deleted only with it.

## Rules and privacy

| Situation | Default | Choices |
| --- | --- | --- |
| External guest (not in the Workspace or Slack workspace) | ask first | process, ask, skip |
| Calendar event marked private or confidential | skip | process, ask, skip |
| Raw transcript and notes | deleted after 90 days | 1 to 3650 days |

- "Ask" puts the question on the owner's card. "Auswerten" (`meeting.accept` with `read: true`)
  lets Zack read it; "Verwerfen" (`meeting.discard` with `skip: true`) keeps nothing but the fact
  that it happened. Both are explicit answers: a button from an older card on a meeting that has
  moved on is refused.
- When Google cannot say whether an event is private (no event found, or the lookup failed), the
  private rule applies; a later look that cannot say keeps what an earlier full look found. A
  meeting not read yet follows the rules as they apply now, also when only its metadata changed:
  one that turns out private before it is read loses its text.
- Every audit event stores who may read it when it is written: the workspace, or a meeting's
  owner. History, `prime`, undo and live events read that and nothing else; a meeting's events are
  its owner's (the workspace's once it is shared) and stay so after it is deleted. The meeting's
  source, series, proposals, cards and health line follow the same rule: the owner, or everyone
  once shared. A history event a person may not see is no cursor for them either.
- A meeting is identified by its platform ID and the source Zack stored for it; metadata on an
  ordinary `source.ingest` never links a source to a meeting.
- An import that was read before its platform was disconnected (or reconnected) is dropped; a
  Google sync checks the connection it read with again right before it changes a Meet setting,
  and records the prepared space only while that connection holds (in the same transaction).
- With the Meetings area off nothing is read, fetched or sent: no Slack canvas, and no
  answer to a canvas shared in a DM. An interrupted extraction waits until the area is on again.
- Each platform can be switched off on its own (`meeting.disconnect`); the stored credential is
  deleted and meetings already in Zack stay.
- Credentials (the Google key) are sealed with AES-256-GCM under a key derived from
  `BETTER_AUTH_SECRET`; operations never return them.

## The model

Meetings use the AI core's job "meeting.extract": one structured call per meeting (per 60,000
characters of a long one, so nothing at the end is lost) that summarises, extracts tasks and
matches them against open work. Which model runs, the monthly budget and the ledger belong to
the AI core; when it says no (no key, budget spent), the meeting shows "wartet auf Auswertung" on
its owner's page and nothing else exists: no task, no card for anyone else. The owner's own agent
may read the text with `meeting.get` (text true) and answer with `meeting.submit`; its answer
becomes proposals like the model's.

## Operations

| Job | CLI | MCP |
| --- | --- | --- |
| What is connected, what is wrong | `zack meeting status` | Code Mode: `zack.meeting.status({})` |
| Recent meetings of a project | `zack meeting list --project consulting --limit 5` | `zack_meeting` with `{"action":"list","project":"consulting","limit":5}` |
| What did we discuss with a customer about a topic | `zack meeting search "Angebot Preis" --person Flockentakt` | `zack_meeting` with `{"action":"search","query":"Angebot Preis","person":"Flockentakt"}` |
| Read a card | `zack meeting get 6b0c8f8e-3f2a-4a8e-9a39-2f3c1f0b7d21` | `zack_meeting` with `{"action":"get","id":"6b0c8f8e-3f2a-4a8e-9a39-2f3c1f0b7d21"}` |
| Accept the proposals shown | `zack meeting accept 6b0c8f8e-3f2a-4a8e-9a39-2f3c1f0b7d21 --proposals 0d6f2c1e-8a4b-4c3d-9e2f-1a2b3c4d5e6f` | Code Mode: `zack.meeting.accept({ id: "6b0c8f8e-3f2a-4a8e-9a39-2f3c1f0b7d21", proposals: ["0d6f2c1e-8a4b-4c3d-9e2f-1a2b3c4d5e6f"] })` |
| Discard the proposals shown | `zack meeting discard 6b0c8f8e-3f2a-4a8e-9a39-2f3c1f0b7d21 --proposals 0d6f2c1e-8a4b-4c3d-9e2f-1a2b3c4d5e6f` | Code Mode: `zack.meeting.discard({ id: "6b0c8f8e-3f2a-4a8e-9a39-2f3c1f0b7d21", proposals: ["0d6f2c1e-8a4b-4c3d-9e2f-1a2b3c4d5e6f"] })` |
| File on another project | `zack meeting file 6b0c8f8e-3f2a-4a8e-9a39-2f3c1f0b7d21 consulting` | Code Mode: `zack.meeting.file({ id: "6b0c8f8e-3f2a-4a8e-9a39-2f3c1f0b7d21", project: "consulting" })` |

In `meeting.status`, a platform health warning includes the English `problem` sentence
and structured `health` data. Its `kind` is `empty` (with `count`),
`none_since_connect` (with `days`), or `quiet` (with `days` and `usualDays`).
`usualDays: null` means the platform usually reports almost daily. Each warning
carries its `provider` for platform-specific setup instructions.

REST: POST `/api/v1/op/meeting.search` with `{"query":"Angebot","person":"Flockentakt","limit":3}`.

Owners of the workspace also use `meeting.connect`, `meeting.disconnect`, `meeting.settings` and
`meeting.sync`; a meeting's owner answers an asking meeting with `meeting.accept` (`read: true`)
or `meeting.discard` (`skip: true`), shares it with `meeting.file` (`team: true`) and deletes it
with `meeting.delete`; anyone adds a transcript with `meeting.add`; agents use `meeting.submit`.
Grouped MCP discovery lists only list, get and search; everything else is in Code Mode, the CLI
and REST.
