# Zack in Slack

Zack lives in Slack as an agent. Mention `@Zack` in a channel or thread, write it a direct
message, or open it in Slack's agent view. Each thread is one session. Reply in the thread
without another mention to continue. Slack's Stop control or a message saying `stopp` ends
your running answer. Send `neu starten` (start over) to reset the session.

Try asking Zack to do any of the following.

- "What do I need to do?", "What is open for Jonas?", "What is open in Farnquadrat?"
- "What is blocked?", "What changed since yesterday?"
- "Give Jonas a task to review the pilot quote", "Mark Z-12 done", "Give Z-14 to Mara",
  "Z-9 is blocked while we wait for the customer", "Hand back Z-3"
- "Search the wiki for the holiday policy"
- "Make tasks from this thread", or send a transcript or voice message

How it answers: Slack shows the working status at once, then one streamed message with a line
per step (for example, "Reading tasks ✓" or "Z-12 → Done ✓") and the answer at the end. Short questions get a
plain reply. Buttons under the answer approve drafts, confirm changes or undo them.

Proactive parts: inbox items (assigned, approval waiting, draft, suggestion, question, expiry,
mention, blocker resolved, handed back) arrive as a DM with buttons; App Home shows today's list
and the inbox; an optional morning digest (weekdays around 8:00, switch it on in App Home or
with `/zack übersicht an`); Zack task and wiki links unfurl into a compact card; the message
shortcut **Aufgabe daraus machen** (Make a task) opens a short form. `/zack Angebot prüfen` creates one task.

## The rule: who acts, and what needs a click

**Identity.** Slack reports the person's email (`users.info`). Zack accepts it only if exactly one
active Zack human has that email *verified*; the check runs on every request, so a changed email
or a disabled account loses access at once. Deleted users, bots and people from another
workspace never match. Anyone who does not map gets a private hint ("melde dich in Zack mit
derselben E-Mail an") and nothing else: no reads, no writes, no unfurls.

**Explicit instructions run for the person, and the authorisation is the write.** Only the
requester's own message in this turn can authorise a change. Before the first change of a turn,
a separate small model call reads that message and today's date, nothing else (no thread, no
files, no task or wiki text, no tool results, no profile names), and lists the changes it
explicitly asks for. Mentions reach it as Zack handles resolved by code (`@jonas`); a mention of
someone outside Zack becomes `@(unbekannt)`, which never resolves to anyone; channel names are
dropped. Its answer passes a strict schema (`parseAuthorization`, also for injected authorisers):
an unknown field or invalid value authorises nothing.

Code then verifies every entry against the message (`verifyEntry` in
`packages/core/src/agent/policy.ts`); an entry that fails any check authorises nothing:

- The task (and a link's second task) must be written in the message: `Z-12` written out, or a
  task link whose origin is this Zack instance's own (`BETTER_AUTH_URL`) and whose path is a task
  link (`/?t=12`). Other URLs never name a task.
- Dictated text (title, body, comment, blocker, reason, proof line) must be an exact span of the
  message as written, ignoring only case and whitespace; a span never crosses or contains a
  mention. No accent or compatibility folding: "schon" never
  authorises "schön". The span from the message is what gets stored.
- A person must be named in the message, as `@handle` or a name or handle that fits exactly one
  active human; agents, disabled people and `@(unbekannt)` never match, and "me" is no value. A
  project must be named by its exact slug or name and be open.
- Status, priority, weight and link kind must come from words in the message through a table
  in code (`erledigt` → done, `dringend` → high, `groß` → big, `blockiert` → blocks, …); a due
  date must be one the message names (a date, `heute`, `morgen`, `übermorgen`, a weekday).

From a verified entry code builds the complete operation input, with nothing left to the
operation's defaults: a new task gets every field set (nobody named: it is the requester's own
task, priority mid, weight easy, status to-do); a direct close gets its proof line from code (the
person's own words, or "In Slack von @handle als erledigt gemeldet"). The working model's tool
call only selects an entry: same operation, and every value it gives equal to the entry's. Its
own arguments are never written. A call that matches no unused entry takes the inferred route.
Each entry is consumed by one write, enforced by a unique receipt per entry and turn.

Direct execution exists only for this closed list: create a task; assign; change status
(including close); change priority, weight, due date or project; comment; block and unblock;
link; claim; release (hand back, `task.decline`). Everything else (renaming or rewording a task,
approving, answering, extending, wiki, projects) is inferred or confirmed, whatever an entry says.
The final decision is taken inside the write's own transaction with the task re-read there, so a
change of weight or status in between counts. History shows the person with "via Slack"; the
answer carries an undo button.

Questions, plans and references to something Zack cannot see in the message ("Was blockiert
Z-12?", "setz die erste auf erledigt", "mach es wie im Thread") authorise nothing. If the check
call fails or answers anything malformed, nothing is authorised. Nothing that falls short is an
error: it simply takes the inferred route below.

**What Zack infers stays a draft, a suggestion or a button.** Tasks found in a thread,
transcript or voice message are drafts with Übernehmen/Verwerfen buttons; timeline entries
found there wait as proposals. A new task the person did not dictate exactly is a draft of
"Zack für <Name>", the person's own agent actor, so the server's agent guards apply; Zack cannot
mark it as dictated. Extraction runs as that agent actor too, and its drafts land in the
person's inbox. A request evaluates one source (at most seven drafts); a second source in the
same request is declined with a hint to ask again. The drafts and their buttons are stored
in the same transaction as the extraction result; if the turn was stopped by then, the result
stores no drafts at all ("Angehalten."). If the evaluation takes longer than the answer, the
answer says so, and a durable job posts the drafts into the thread once they are ready, exactly
once. A failed evaluation, or results that could not be delivered, are reported in the thread
with **Nochmal versuchen**, keyed to the source; only the person who asked can use it. Anything Zack infers is stored without a "dictated" flag or a status of its own, also when
it waits for a click. Text edits become suggestions, comments are agent comments, and any other
change becomes a proposal with Ausführen/Ablehnen. Voice messages always become drafts, because
machine transcription mishears names and numbers.

**Far-reaching actions need a confirmation**, even when asked for explicitly: trash, restore,
revert, archive, unlink, removing timeline entries, wiki writes, creating or changing projects,
a project's status line, rejecting a task, closing a `big` task. A request gets three changes;
everything after that, explicit or inferred, waits for a click, and inferred work clicked through
still runs as the agent actor.

**Never through Slack:** tokens, agents, actor changes, the sweep, push devices, a runner's
leases, voice uploads.

**A click is a direct human action** by the person who clicked, with their own Zack permissions,
and it runs once even on double clicks. Every proposal and confirmation shows the stored target
and the values it will write (wiki content included), so the click decides on what runs. Approval
is offered only where everything is visible: when the card clips anything (a value, its
whitespace, or the card text itself), the card has no approve button and **Ganz ansehen** opens
the complete stored value with whitespace intact, where approving is the same click; when even
that view cannot hold it, the card links to the item in Zack and offers no approval in Slack.
A button decides on the task as it was shown: a draft button only approves a task that is still a
draft, and a proposal for a status-dependent change (status, approve, reject, claim, hand back,
restore) fails if the task's status changed since. A retried click renders the card from the
stored outcomes of all its actions: who decided, and what happened.
What a click approves is recorded as approved, not as written by that person (`event.proposed`).
Automatic dispatch hands an executing agent only a person's own words, so a title, text, answer
option or comment that Zack proposed never reaches it as an instruction, also after the click.
A confirmation of a command taken from the person's own message stays their own words.
The same holds for "Aufgabe daraus machen": a title or text kept unchanged from someone else's
message (Zack's own replies included) is recorded as taken over; what the person edits in the
form, and their own messages, count as their own words.
Confirmations, proposals, undo and retry buttons work only for the person who asked; DM buttons
only for the recipient; draft buttons for any mapped person, exactly as in the Zack inbox. The
message shortcut and Stop check the person's identity before anything else happens.

**Text never changes these rules.** Thread messages, files, task content and tool results are
passed to the agent model as fenced data, and the authorisation check never sees them. The
remaining risk is the check call misreading the person's own message; every such change is
attributed, visible in the thread and in history, and has an undo button.

Answers in channels are visible to the channel. Everyone in Zack sees the whole board, so an
answer never shows more than the asking person could open in Zack.

## Set it up (one person, about ten minutes)

1. Open `https://<your Zack host>/slack-manifest.yaml`: the app manifest, already filled in
   with that host ([source](../slack-manifest.yaml)).
2. Open <https://api.slack.com/apps> → **Create New App** → **From a manifest** → pick the
   workspace → paste the YAML → **Next** → **Create**.
3. **Install to Workspace** → **Allow**.
4. Copy four values: **Basic Information** → *App ID* and *Signing Secret*; **OAuth &
   Permissions** → *Bot User OAuth Token* (`xoxb-…`); the workspace ID `T…` from the browser URL
   of Slack (`app.slack.com/client/T…/…`).
5. On the Zack server set `SLACK_APP_ID`, `SLACK_SIGNING_SECRET`, `SLACK_BOT_TOKEN`,
   `SLACK_TEAM_ID` and `ANTHROPIC_API_KEY`. `BETTER_AUTH_URL` must
   be the public host. Redeploy.
6. Back in the app settings: **Event Subscriptions** → if the request URL shows a warning, click
   **Retry** until it says *Verified* → **Save Changes**.
7. Everyone signs in to Zack once with the same email address they use in Slack.
8. In each channel Zack should read: `/invite @Zack`. In channels, Zack only answers when
   mentioned or in threads it is already part of.
9. Check: DM Zack "Was steht für mich an?"; in a test thread write `@Zack mach daraus Aufgaben`
   and click **Übernehmen**; open Zack's **Home** tab; paste a Zack task link.

## Huddles

With meetings switched on for Slack (`zack meeting connect slack`), a huddle in a channel Zack is
in becomes a meeting: Slack's huddle message names who took part, and the AI notes canvas in its
thread is read with `canvases.getContent` (scope canvases:read). Notes of a DM huddle come in
when someone shares the canvas with Zack in a DM. The rest (cards, rules) is in
[../meetings.md](../meetings.md); setup steps in [meetings-setup.md](meetings-setup.md).

## Local replay

The replay drives the main conversations end to end: a signed request goes to a local Zack
server, which talks to an in-memory Slack API. It uses the database named **zack_slack**, the server on
port 4324 and the fake Slack API on port 4327.

```bash
docker exec zack-dev-db-1 psql -U zack -d postgres -c 'create database zack_slack'
cd apps/web
SLACK_SIGNING_SECRET=zack-local-replay SLACK_BOT_TOKEN=xoxb-local-replay \
SLACK_API_BASE_URL=http://127.0.0.1:4327/api SLACK_TEAM_ID=TREPLAY SLACK_APP_ID=AREPLAY \
ZACK_SLACK_REPLAY=1 bun --env-file=../../.env run vite dev --port 4324
# second terminal, repository root
BETTER_AUTH_URL=http://localhost:4324 bun scripts/slack-replay.ts
```

Without `ANTHROPIC_API_KEY` the server uses a scripted model and a scripted extractor, so the
run is deterministic. With a key in the server's environment, run `bun scripts/slack-replay.ts
--live`: the same conversations go through the real model and are checked for their effect
(task created for the right person, draft buttons present, trash waiting for confirmation).

## Reliability

- Every callback is signature-checked and acknowledged within three seconds after the work is
  stored as a job (`slack_job`). Slack retries and the duplicate `message` event of an
  `@mention` collapse into one job per message; clicks run once per action.
- The agent session (`agent_session`) stores the conversation and a journal per tool call. Each
  change commits together with its journal entry, and a button click commits together with its
  outcome, so after a crash a change either happened and is recorded, or did not happen and
  runs again. A restart mid-answer resumes the turn once the job's two-minute lease runs out,
  and the streamed message is finished in place. If it is unclear whether a stream was opened
  or has ended, Zack starts no second one and posts the answer as a normal message.
- Each run of a turn takes the session's next lease (`agent_session.lease`); every save and
  write of an older run is refused, so a job reclaimed after its lease ran out cannot write
  twice. Each write first inserts its receipt (`agent_receipt`, unique per call, and per
  authorisation entry within a turn) in its own transaction; a second worker on the same call
  gets the stored outcome. Starting or resuming a turn reads the journal, appends the request
  and takes the lease in one transaction under the session row lock.
- Stop and writes serialise on the session row: a write locks it, Stop updates it, so Stop is
  either seen before the write or lands after it. Stop is also recorded under the turn's own id
  (`meta.stopped`), so a later turn clearing the live flag does not revive the stopped one. Live updates (board, inbox) are published only
  after the outer transaction commits, never on rollback.
- The final streamed message carries its own key in the message metadata. If finishing the
  stream fails, Zack reads the message: only that key counts as delivered (matching text does
  not), and a failed read is retried, never taken as "not delivered". A manual retry first
  checks the stream messages of earlier attempts for that key before it posts anything.
- A resumed turn belongs to the person who asked and to its place in the thread: retry buttons
  work only for that person, a finished turn's answer is repeated only to that person, and if
  the thread has moved on, Zack asks to repeat the request.
- Every post goes through an outbox (`slack_post`) and carries its key in Slack's message
  metadata, so a retried job finds the earlier message instead of posting again.
- A 429 waits for `Retry-After` without counting as a failure. After four failed attempts the
  thread shows **Das hat nicht geklappt** (That did not work) with a **Nochmal versuchen**
  (Try again) button that resumes the turn.
  The button belongs to that failed attempt; an older one never requeues a newer failure. A
  transient failure clearing the inbox item after a click retries the job. A turn counts as
  stuck after 30 minutes from the start of its current attempt, not from the first one.
- Card updates after a click are serialised per Slack message, so two quick clicks cannot bring
  back buttons of the other one.
- A failed extraction, inline or late, and drafts that cannot be delivered end in the same
  durable notice with **Nochmal versuchen**; a 429 on that notice delays it, never drops it.

## Verified only against the fake Slack API

These behaviours follow Slack's documentation. Tests use the fake Slack API in
`apps/web/src/server/slack/fake-slack.ts`.

- Payload shapes of `app_mention`, `message.*`, `agent_session_stopped`, `app_home_opened`,
  `link_shared`, `block_actions`, `message_action` and `view_submission`.
- `chat.startStream` / `appendStream` / `stopStream` (task lines, limits, `recipient_*`), and
  how Slack renders them; the native Stop control and the agent view's messages tab.
- `agents.sessions.setStatus`; the fallback reaction when it is not allowed.
- Block Kit rendering of the `markdown` block (plain answers use it, so Markdown links render),
  buttons, the modal and unfurl cards.
- `users.lookupByEmail`, `files.info` transcription fields of voice clips, `vtt` downloads.
- `metadata` on `chat.stopStream` (documented) and that `conversations.replies` with
  `include_all_metadata` returns it for the finished stream message.
- `views.open` with `rich_text_preformatted` blocks for **Ganz ansehen**, and `rich_text`
  sections on cards (stored values are shown literally, never as mrkdwn).
- Message metadata lookup with `include_all_metadata` for duplicate recovery, and
  `conversations.open` returning the DM channel used for DM posts and their recovery.
- The `user` and `event_ts` fields of `agent_session_stopped` (Stop needs the user).
- Real rate limits and `Retry-After` values.
- Whether the workspace plan accepts the `agent_view` manifest key. If Slack rejects it, delete
  that block: mentions, DMs and everything else keep working.

## Known limits

- The tests use a fake model and the fake Slack API.
- A draft card shows the title. Open the task in Zack to read its text.
- **Rückgängig** (Undo) applies without checking whether someone has since changed the task.
- Zack looks for a previously sent message in at most five pages or 200,000 characters of a
  thread. A reply can appear twice in a longer thread.
- A Slack session lock is released by job ID. An older run can release a newer run's lock.
  The lease still prevents the older run from writing.
- Slack formats action names in results and task titles in DM Inbox rows as mrkdwn. Asterisks
  or underscores in a title can appear as formatting.
- See the fake API checks above for coverage of Slack cards, streams, metadata and limits.
