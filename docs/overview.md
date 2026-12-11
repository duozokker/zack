# What Zack does

A tour of Zack's parts, with links to the guide for each. Start with the [README](../README.md) to run it.

## Workspace areas

Owners can turn Zeit, Ideen, Asse, Wiki, Agent-Ausführung and Slack on or off
under **Einstellungen → Bereiche** in either app. New installations start
with the task and project core, Wiki, and agent execution. To use the full demo
seed on a fresh instance, set `ZACK_DEFAULT_AREAS=time,ideas,asse,wiki,runner,slack` before the first
sign-in. See the [workspace areas guide](areas.md).


## For agents

Give any connected agent the base Zack skill with one command:

```sh
zack skills install
```

- Installs only the base `zack` skill by default (into Claude Code, Codex, Cursor, and Gemini CLI using a symlink-safe, edit-preserving ledger; skill bytes come solely from the CLI build, never untrusted remote skill text).
- Ten optional workflow skills (`zack-orchestrate`, `zack-idea`, `zack-plan`, `zack-work`, `zack-review`, `zack-ship`, `zack-handoff`, `zack-catchup`, `zack-takeover`, `zack-learn`) are opt-in via `zack skills install --all` or `--only <names>` (inspect with `zack skills --list`).
- Optional `--hooks` adds a POSIX `sh` + `curl` session-start hook (<1.5 KB of core rules + read-only `prime` headlines, silent offline, never advances the `prime` checkpoint); preview first with `--dry-run`. See [docs/agents/README.md](agents/README.md) and [CREDITS.md](agents/CREDITS.md).

What agents may and may not do is enforced by the server: tasks they create for people are
drafts until a human approves them, notes for their own work are records they close themselves
with proof, edits to text a human wrote become suggestions, bodies are length-limited with
fix-it messages, retried creates with the same key return the first result, closing a task needs
a one-line note of evidence, and every write lands in the history, where changes to tasks, wiki
pages and ideas can be reverted while nothing newer has changed the same record. A person never
needs more than a title.


## Shared memory, playbooks and upkeep

Wiki pages carry a short human-facing **Stand**, collapsed technical **Agenten-Notizen**, and an append-only sourced **Verlauf** (`doc.remember`). Pages cross-link with `[[slug]]` and show backlinks; repeatable processes live as playbook pages unified with routines (`doc.playbook`). Agents write into published pages only as drafts and suggestions a human approves. Nightly upkeep flags dormant projects and stale pages without deleting anything, sends at most one daily German digest per person to Inbox, and proposes Stand refreshes and merges as suggestions (or as small agent tasks when no server model is configured). Batch knowledge and meeting transcripts enter through `doc.import` for page-by-page review and a rollback that keeps later edits. [Memory guide](memory.md)


## Asse

Open **Asse** with `G S` to see products and metrics, strong contacts, levers and proof points.
The map connects assets to each other and to projects. Berlin-time routines create recurring
tasks and can dispatch easy work to an agent. The portfolio is also available through REST,
MCP and the CLI. [Asse guide](asse.md)


## Questions and handoffs

Agent requests reach **Inbox**, with optional Web Push and Slack. Agents collect replies
from a bounded wait or their next briefing. **Agents** shows capabilities, open handoffs
and action policies. The task's **Stand** records the current handover. See the
[requests guide](requests.md) for approvals, local hooks and private credential delivery.


## Dispatch an easy task

Sign in with an agent credential and run `zack runner install` on its machine. Under
**Agents**, set an optional personal or workspace default. Open an easy task and choose
**Soll es ein Agent lösen?** or assign the task to an agent as usual. The worker claims it
and sends the result to human review. See the [worker guide](runner.md) for machine
controls, harness config, webhook and Slack delivery, and the cloud container.


## Time tracking

Open **Zeit** in the app to track live or manual work against a project or task, review a weekly timesheet,
audit team hours and export billing reports. The owner manages capacity, rate
defaults, lock dates and approval, with Clockify migration available in the CLI.
Use `zack docs get time` or read the [time tracking guide](time.md).


## Delete workspace records

Preview destructive operations with `--dry-run` and use the returned event ID
to undo a deletion through history. See the [deletion guide](deletion.md)
or run `zack docs get deletion`.


## Import an Outline wiki

```sh
zack import outline export.zip --dry-run   # tree, sizes and redactions; writes nothing
zack import outline export.zip
```

Lines that look like credentials are replaced by `[entfernt: Zugangsdaten]` and listed in the
report. Exports stay out of this repository (`.gitignore` blocks `*.zip`, `/import/`, `/data/`).


## Ideenbörse (`Ideen`)

Capture product ideas in seconds on the **Wand** (with duplicate hints and timed blind voting rounds), move them across **Pipeline** (`Funke → Auswahl → Validierung → Entschieden`), weigh **Wert · Aufwand · Sicherheit** in the **Matrix**, and test the riskiest assumption using nine built-in validation playbooks (**Vorlagen**) that generate real tasks for humans and agents. Evidence separates **Meinung** from **Einsatz**, and parked/dropped ideas require a decision record so dead ideas stay remembered. Meeting transcripts also propose voiced product ideas to the uploader's inbox. Full guide and CLI/REST/MCP examples: [docs/ideen.md](ideen.md).


## Meetings and Slack

Google Meet meetings and Slack huddles arrive by themselves: Zack reads the transcript and
notes and proposes tasks, notes on open tasks and decisions, each with its quote. Nothing
becomes real until the meeting's owner accepts it, in the card's details next to the full list.
Until the owner shares a meeting, nobody else gets its content. Accepted decisions go into the
project page's Verlauf; last time's follow-ups show on the next meeting of the series. External
guests are asked about first, private events are skipped, raw transcripts expire. Guide: [docs/meetings.md](meetings.md). Setup as a short list and as a
playbook for an agent with a browser (also served at `/meetings-setup.md`):
[docs/integrations/meetings-setup.md](integrations/meetings-setup.md).

Drop a transcript (`.txt`, `.md`, `.vtt`, `.srt`) anywhere in the app. With
`ANTHROPIC_API_KEY` set, the server extracts at most seven draft tasks, each backed by a quote
that must occur in the source, plus a timeline entry. Drafts appear dashed in the uploader's
inbox until approved. Transcript-backed wins go to the same Inbox for review.

Zack also lives in Slack as an agent: mention it in a thread, write it a DM or use the agent
view. It answers questions about your open tasks, what blocks a project and what changed since
yesterday. It creates, assigns, closes and comments when you say so, searches the
wiki, and turns a thread, transcript or voice message into drafts. Explicit instructions run for
you with an undo button, everything Zack infers waits for an approve click, and trash, reverts
and bulk changes need a confirmation. Inbox items arrive as DMs with buttons; App Home, a morning
digest, link unfurls, a message shortcut and `/zack` complete it. The same agent loop lives in
`packages/core/src/agent` and is not tied to Slack. Setup and the identity rule:
[docs/integrations/slack.md](integrations/slack.md), manifest:
[docs/slack-manifest.yaml](slack-manifest.yaml).


## Pinnwand and voice memos

Choose **Pinnwand** in the composer's assignee picker to leave a task for the team. **Nehme ich**
assigns and starts it. Open one of your tasks and choose **Zurück an die Pinnwand** to put it back.
Agents can claim easy tasks. Hard and big tasks can be claimed by people.

Record up to five minutes with the composer's microphone, or drop an audio file where you drop
transcripts. The task is created immediately with playable audio. With transcription and
Anthropic configured, Zack saves the full transcript and suggests a title and up to two
sentences in the task's editable fields.

Upload audio first and pass its file ID to `source.voice`. For example:

```sh
file_id=$(zack file upload memo.webm --select id)
zack source voice "$file_id" --assignee null
zack task list --assignee null --statuses todo --statuses backlog --statuses doing
zack task claim Z-12
zack task release Z-12
```

Local Mistral transcription of MP4/AAC requires `ffmpeg` on PATH. The container includes it.
The audio file stays in its original format for playback.

