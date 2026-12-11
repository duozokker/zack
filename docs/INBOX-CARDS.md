# Inbox cards

Everything in the Inbox that needs a person's decision is a **card** in one stack: same
gestures, one counter, one empty state, one order. A card type is **one file**; the stack
knows nothing about kinds.

## Add a card type

Create `apps/web/src/inbox/cards/<name>.card.tsx` and export `cardType`. It is picked up by
`import.meta.glob` in `inbox/registry.ts`; nothing else to register.

```ts
export const cardType: CardType = {
  id: "connect",
  groupKey: (item) => (item.kind === "agent_connected" ? `connect:${item.id}` : null),
  useCards: (items, env) => items.filter(...).map((item): Card => ({ ... })),
};
```

- `groupKey` is pure. It says whether an inbox row is this type's (`null` = not mine) and
  returns the server's card key (`item.card`). A row no card type claims is still shown by
  the registry as a plain card.
- `useCards` is a hook (queries for what the row lacks). Return cards only when complete.
- Types, with docs: `inbox/contract.ts`. German text lives in one `text` object per file.

## The card contract

| Field | Meaning |
| --- | --- |
| `key`, `type`, `at`, `due?` | identity and order |
| `eyebrow`, `chip?`, `from?`, `title`, `why?`, `body?`, `ask?`, `meta?`, `project?` | the same regions on every card; the frame draws source (person, own agent, another's agent) and project from `from` and `project` |
| `question?` | a question with options: taller options, the glut glow |
| `group?` | only for a card without rows; the registry places every other card by its rows' `role` |
| `facts?` | exactly what is approved (name + value), shown in full, never cut |
| `options` (0 to 4) | `label`, `hint?`, `tone`, `swipe?`, `arm?`, `ask?`, `run`, `undo?`, `step?` |
| `replies?` | free-text answers (key R); `secret` for credentials; `optional` lets it be sent empty (a reason a person may skip); `note` is said beside the field, in the card and in its details |
| `detail?` | opens in place on tap, click or Enter (Esc closes); the card keeps its size |
| `open?` | opens the thing itself (O) |
| `items` | the inbox rows the card stands for; hidden at once when decided |

## Blocker or record

A **blocker** stops a person or an agent until this person acts: a question with options, an
approval before a step that cannot be undone, a hand-over, something a colleague (or a
colleague's agent) puts on this person's plate. Blockers are the pile.

A **record** ("Notiert") is something an agent wrote down for its own work, or for another
agent of the same person. Nobody waits for it. It is not in the pile and not in the counter; it
sits in the **Notiert** list under the pile (grouped by agent, one action for all, one per row,
a sentence that says what it is).

Anything a person can only acknowledge, and that blocks nobody, is a record too: an
informational notice from the background AI, a time-budget warning or reminder, a harness
prompt that can only be answered in its terminal ("Gesehen" only), a returned or withdrawn
hand-over or request, a change a person's own agent applied to one of their wiki pages or a
clean duplicate merge applied by nightly upkeep (`doc_change`: "Passt" or "Zurücknehmen",
which reverts the whole change or merge in one step; only the page's person or a workspace
owner may press it), the one-time "Bereiche prüfen" hint, and a daily digest whose lines are
only hints or notices (tasks that look alike, broken links, already-dormant projects, or a
statement the nightly source check found no backing for).

One shared answer, `packages/core/src/inbox-cards.ts` (`@zack/core/inbox-cards`), says for
every row which card it belongs to (`inboxCardKey`: an assigned and an answer row of one task
are one card) and whether that card waits (`inboxRowRole`; the draft decision itself stays in
`ops/records.ts`). `inbox.list` stamps `card` and the card's `role` on every row, and every
number a person sees is `waitingCards(rows).length`: the pile, the header, the rail, the app
badge, the push badge, `prime` and Slack's digest. Card types do not carry a placement rule:
the registry puts a card in Notiert when all its rows are records. A mention and a draft
harvested from a source wait for a person, so they are pile cards.

An `assigned` row for a task an **agent made for its own person** (or for another agent of
that person) is a record as well ("Gesehen", the task stays as it is). It is the same circle
rule as drafts (`inOwnCircle`), and the row does not say whether the agent created the task
confirmed or assigned it later: either way the agent put work on its own person's list.
Whatever a colleague or a colleague's agent assigns, and a task handed back with a comment,
still waits. `inboxRoleSql` (`ops/records.ts`) says the same in SQL for Slack's instant notice.

## Three lines

Every card says why you see it (`why`), what is needed (`ask`) and, on the affirmative option,
what it does (`hint`). A generic "Freigeben" stays only where it is an approval of a step.
A card that would have nothing to decide belongs in Notiert.

## Order

`inbox/order.ts`: first what an agent is stopped on until this person acts (`waiting`: an open
key request, approval, credential, take-over or question, not a terminal prompt or a hand-over
someone else decides), the earliest deadline first; then people before agents; then the earlier
deadline; then arrival; then key. The pile holds blockers only, so no kind is special: a card
says itself whether someone waits on it.

`reconcile` keeps the order a person is working in: new cards join the **end**, removed ones
drop out. Nothing jumps under the thumb. When a waiting card arrives behind a card nobody waits
on (`waitingBehind`), one quiet line above the pile says who waits and on what; a click or `F`
brings it to the front. A card the person put back (↓) is not named again. Stack and List show
the same queue and the same line; the desktop does the same (`Model::waiting_behind`).

A request opened from its link after it ended (`/inbox?r=<id>`) says what it settled on: the keys
released, then who answered, when and through which door (`request.list` `answeredBy`,
`answeredVia`: `ui`, `desktop`, `slack`, `api`, `cli`, `mcp` or `system`), or what happened when
nobody answered by the deadline. The door comes from the audit event of `request.answer`; a change
made in the signed-in desktop app carries `app: true` there, because its requests arrive as `api`.
Answers from before that mark read as `api`.

## Directions

Same meaning on every card type: **right** = yes / confirm / the recommended option,
**left** = no / not now (discard, back to backlog, give back). At most one option per
direction. A direction without an option moves the card to the back. Irreversible options
(`undo: "none"`) are marked `arm: true`: a swipe or arrow only arms them ("Nochmal"); the
number key or a tap does it; it disarms after 6 s.

## Keys

`1`–`4` option · `→` / `←` option in that direction · `↓` `J` next (card to the back) ·
`↑` `K` back · `Z` undo · `F` the waiting card named above the pile to the front · `R` focus the first free-text reply · `Enter` the recommended answer on a
question card, details on every other card (list view: opens the row) · `D` details on every card
(a tap on the card too) · `O` open the thing. A decision never blocks: the next key acts on the next card.

## Questions

A question with options (`question: true`) is taller, shows the consequence it can name (the
recommended one is marked), ends with a free-text row (**Etwas anderes …**, Something else, R, Enter sends) and,
after an answer, says for a moment where it went: `inbox/delivery.ts` (**Antwort ist bei X zugestellt** (Answer delivered to X), switching to **… arbeitet weiter**
(X resumed work) once the server sends `request.woke_at`).
Enter and `→` send the designated answer when there is one (a request's `recommended`). Task
questions have none (the API takes two or more plain options), so there Enter opens the details
and the person picks with `1`–`4`. A focused control keeps its own Enter.
For multiple choice, tick the options and confirm with `1`, `→` or Enter on the card. A recommended option starts checked. Assigned tasks offer **Annehmen** (Accept) and **Zurückgeben** (Hand back); a return asks for a reason and shows it on the sender’s card. A completed handoff return appears in Notiert. On a lost-run question, Enter takes over the work and opens delivery to the original requester.

A credential card says next to its field where the value goes: stored encrypted for the asking
agent, fetched once within an hour, then gone.
The free-text reply field accepts typed text.

## Harvests

Cards with `batch: { key, label }` in Notiert are one row ("N Vorschläge aus der Ernte"). Its
only action is "Durchsehen"; accepting in a group is offered after they are shown. Drafts
harvested from a source are blockers on the server (a person reviews what was extracted), so
today they are pile cards and the batch row applies only to noted cards.

## Bursts

Drafts that one agent made for one person in one go are **one card**, "47 Entwürfe von
@agent". Nothing is stored: `groupBursts` (`inbox-cards.ts`) re-keys the rows
`listInbox` stamps, so the counters follow without knowing about it. Only drafts that wait
for the person (`role: "blocker"`, with a task) take part.

- **One go:** same agent, same person, and either the same `source` (however long it took),
  or a stream with no gap over `burstGapMinutes` (20) and no more than `burstSpanHours` (2) in
  all. A pause or a long stream starts a second card; hours apart are never glued.
- **One draft** is an ordinary card. A second one from the same agent turns it into a burst.
- **New drafts while open:** they join the card (same key while the first draft stays); the
  stack keeps the first-seen key, so a partly taken burst does not jump.
- **Look through, take, discard:** the card shows the first three, **Durchsehen** (Review) opens the
  list in place with a checkbox per draft. **Alle übernehmen** (Accept all) calls `task.approve` for all drafts.
  **k übernehmen** (Accept k) approves the checked ones. **Rest verwerfen** (Discard the rest) calls `task.reject` for the others.
  Every choice is `actions.run` with a chain, so one `Z` reverts the whole step. No new
  operation.
- **Keys** as in the harvest: 1 to 4 pick an option, ←/→ decide, Enter opens the list, Space
  ticks a draft.

## Undo and optimism

`run` goes through `useTaskActions().run({ undoLabel, ... })`: the history event is what
`Z` reverts. The stack hides the card before the call returns and brings it back if `run`
throws; a `conflict` (already decided elsewhere) keeps it gone and refetches. `undo: "none"` for what the server cannot revert (handoff decisions, credentials).

## Examples in the card registry

- `areas.card.tsx` shows the one-time **Bereiche prüfen** (Review areas) record in **Notiert** (Noted).
- `notice.card.tsx` shows background AI notices in **Notiert**.
- `time.card.tsx` puts submitted weeks in the stack for approval. Returned weeks, runaway timers, start reminders and budget warnings appear in **Notiert**.
