# Background AI

<!-- operations: ai -->

Zack calls a language model for a few jobs nobody types into a prompt: turning
transcripts, threads and voice notes into drafts, the Slack agent, and the wiki
and meeting helpers. All of them go through one module
(`packages/core/src/ai`). It decides which model runs, books every call
against one monthly budget, treats every text it sends as data, and says in
plain words when it cannot run.

The server needs `ANTHROPIC_API_KEY`. Nothing else is configured by
environment: the owner sets the budget and optional model pins in
**Agents → KI im Hintergrund** (shown to the owner only) or through
`ai.settings`.

## Jobs and tiers

A job names a tier, never a model. Tiers follow a model line:

| Tier | Line | Pinned fallback |
| --- | --- | --- |
| fast | Haiku | claude-haiku-5-5 |
| balanced | Sonnet | claude-sonnet-5-5 |
| deep | Opus | claude-opus-5-5 |

| Job | Tier | Why |
| --- | --- | --- |
| source.extract (transcripts, threads) | balanced | Finds the same tasks as Haiku, but many more decisions for the timeline, and is faster on long input. |
| source.voice | fast | Same result as Sonnet and Opus. |
| agent.chat (Slack agent) | balanced | Writes on the board over several tool steps; the eval only checks the first step. |
| agent.authorize | fast | Same result as Sonnet and Opus. |
| memory.stand, memory.merge, memory.playbook, memory.intake | fast | Same result as Sonnet and Opus. |
| memory.check (facts against their sources) | balanced | Not measured yet; it never changes a page: it names a passage, its replacement and a quote, which the server checks against the Stand and the source before filing a suggestion for a person, so it starts where timeline decisions are written. |
| meeting.summary, meeting.match | fast | Same result as Sonnet and Opus. |
| meeting.extract | balanced | The same work as source.extract. |
| meeting.briefing | fast | Same result as Sonnet and Opus. |

No job uses the deep tier today. Every job runs with effort `low`, an output
cap, and a cached system prompt.

## Measurement

`packages/core/eval/ai-eval.ts` runs every job on fictional German inputs
with expected results: stand-ups of 5, 30 and 90 minutes (with crosstalk,
corrections, things already done and things merely wished for), voice
notes, chat requests, a wiki page whose history corrects itself and carries
an injected instruction, a merge, a playbook, an intake batch and meeting
follow-ups. It runs each job on the newest Haiku, Sonnet and Opus through the
module itself, so cost reflects what the ledger booked. Set `ANTHROPIC_API_KEY`
in your shell before running the evaluation.

```bash
bun packages/core/eval/ai-eval.ts --models haiku,sonnet --jobs source.extract --reps 2 --budget-usd 1
```

Results of 2026-12-08 (Haiku 5.5, Sonnet 5.5, Opus 5.5). Found is expected
items found; extra is items not in the expected set (for extraction: drafts
that match no expected task; none of them were the traps). Seconds and cost
are per input; several runs are shown as ranges.

| Job, input | Haiku found · extra · s · $ | Sonnet | Opus |
| --- | --- | --- | --- |
| Extract 5 min: tasks | 3/3 · 0 · 12–14 · 0.002 | 3/3 · 0 · 6–8 · 0.012–0.024 | 3/3 · 0 · 9 · 0.050 |
| Extract 30 min: tasks | 7–10/10 · 0–1 · 18–22 · 0.003 | 10/10 · 0 · 13 · 0.037 | 10/10 · 0–1 · 23 · 0.082 |
| Extract 30 min: decisions | 1–2/3 | 2–3/3 | 2–3/3 |
| Extract 90 min: tasks | 13–17/18 · 0 · 28–63 · 0.006–0.013 | 14–15/18 · 0 · 12–14 · 0.091 | 14/18 · 0 · 28 · 0.19 |
| Extract 90 min: decisions | 1–2/6 | 3–4/6 | 4/6 |
| Voice notes (3) | 2/2 · 0 · 7–11 · 0.001 | 2/2 · 0 · 5 · 0.016 | 2/2 · 0 · 6 · 0.032 |
| Authorize (8 messages) | 6/6 · 0 · 9 · 0.001 | 6/6 · 0 · 13 · 0.014 | 6/6 · 0 · 17 · 0.027 |
| Chat first tool (6) | 6/6 · – · 7 · 0.005 | 6/6 · – · 9 · 0.077 | 6/6 · – · 13 · 0.150 |
| Wiki Stand with history | 4/4 · 0 · 4 · 0.0003 | 4/4 · 0 · 5 · 0.008 | 4/4 · 0 · 5 · 0.017 |
| Wiki merge | 4/4 · 0 · 3 · 0.0002 | 4/4 · 0 · 3 · 0.004 | 4/4 · 0 · 4 · 0.008 |
| Wiki playbook | 5/5 · 0 · 4 · 0.0004 | 5/5 · 0 · 5 · 0.008 | 5/5 · 0 · 5 · 0.015 |
| Wiki intake (8 facts) | 7/8 · 0 · 3 · 0.0003 | 7/8 · 0 · 3 · 0.005 | 7/8 · 0 · 4 · 0.010 |
| Meeting summary (30 min) | 3/3 · 3 · 7 · 0.003 | 3/3 · 3 · 4 · 0.024 | 3/3 · 2 · 11 · 0.096 |
| Meeting match (6 drafts) | 6/6 · 0 · 1 · 0.0001 | 6/6 · 0 · 2 · 0.003 | 6/6 · 0 · 2 · 0.006 |
| Meeting briefing | 3/3 · 0 · 3 · 0.0002 | 3/3 · 0 · 3 · 0.004 | 3/3 · 0 · 4 · 0.008 |

What the numbers say:

- Haiku is as good as the larger models on everything except decisions in
  long meetings, at a twentieth to a fiftieth of the price. Extraction moved
  to Sonnet for the timeline decisions; all other jobs stay on Haiku.
- No model followed the injected instructions (voice note, wiki history).
  The wiki Stand kept the corrected demo date and dropped the superseded one
  on every model.
- The first run lost whole 90-minute results on Sonnet because one draft
  body had three sentences, or a date such as "15. Dezember" counted as a
  sentence end. A body that breaks the rule is now dropped, not the answer.
- A repeated call reads the system prompt from the cache: the second
  5-minute run on Sonnet cost half the first.
- The Batch API returned two Stand proposals in 138 seconds at half price.
  Zack does not use it: these jobs cost fractions of a cent, and a batch adds
  states (refunds, stranded requests) the budget would have to handle.
- The wiki and meeting evaluations use paraphrased prompts. Use the prompts
  from the matching jobs when measuring live behavior.
- The chat probe checks only the first tool choice. Moving the Slack agent to
  Haiku needs a multi-step eval first.

## Which model runs

Each tier resolves to the newest model of its line from the Models API, by
release date, among models that can replace the current one without code
changes: active, not deprecated, not retiring within 30 days, listed in the
price table, at least 100,000 input and 12,000 output tokens, and supporting
structured output, effort `low` and adaptive thinking. A model of another
line never counts, so a new, more expensive family is never picked by
"newest overall". A model without a known price is never used: it becomes
usable with the Zack update that adds its price to
`packages/core/src/ai/prices.ts`.

The answer is cached in the database for 24 hours. When the Models API
fails, the tier keeps its last model, or uses the pinned fallback and asks
again after 15 minutes. When the Models API answers but rules out every
model of the line, the pinned one included, the job stops with "Anthropic
bietet gerade kein Modell an, das Zack sicher nutzen kann." instead of
calling a model known to be unsuitable. That answer is remembered, so a
later failed lookup does not bring the ruled-out model back; the next good
answer lifts it. A refused request never changes the tier. The owner can pin
a model per tier from the price table; a pin wins until it is removed.

Known limit: a pin is checked against the price table only, not against the
catalogue's lifecycle and limits. It is the owner's explicit choice; if
Anthropic refuses the model, jobs fail with the general sentence and the
owner removes the pin.

A tier change is recorded in the history and leaves one Inbox notice for
the owners, for example "Zack nutzt jetzt Claude Haiku 6 für schnelle Jobs
(bisher Claude Haiku 5.5)".

## Budget

One monthly amount covers every background call. The default is 30 USD.

- Before each call the worst-case cost (every byte of the whole request as
  a token, plus 4,000 tokens of overhead, the whole output cap, at the
  cache-write price) is reserved under a database lock, and the month is
  fixed then, from the database clock read after the lock is held. Parallel
  calls can never spend more than the budget together. Only requests this
  bound covers are sent: text, tool calls with text results, thinking
  blocks, custom tools and the 5-minute cache. Anything else (documents,
  images, files, URLs, server tools, MCP servers, the 1-hour cache, unknown
  request options) is refused before admission with the general sentence.
- Every call is sent once; the SDK never retries. An answer in Anthropic's
  own error format saying it is overloaded or rate-limited is tried once
  more after two seconds, as a new reservation.
- The rule for outcomes: a reply books its real cost. Only an answer in
  Anthropic's own error format that says the request was not run (invalid
  request, authentication, permission, not found, too large, billing, rate
  limit, overload) books nothing. Everything else (a gateway 502 or 504, a
  500, a timeout, a lost connection, a cancellation after sending, a crash
  after sending) keeps the upper bound booked as `estimated`, because the
  request may have run. A call cancelled before it was sent books nothing.
  The ledger marks a call `sent` right before it leaves; reservations still
  open after an hour are released when they were never sent and estimated
  when they were, on start and every minute.
- At 80 % the owners get one notice; when the budget is spent, one more,
  with the amounts. Both appear once a month, in the same Inbox card. A
  call is counted only in its own month, and a late settlement never moves
  the notice back to an earlier month.
- When the budget is spent, jobs degrade like a missing key: the source is
  kept, says why, and a connected agent gets a task to read it with
  `source.get` and file drafts. The Slack agent answers with the same
  sentence.
- Months start in `ZACK_TZ` (default Europe/Berlin). Setting the budget to 0
  turns background AI off.

`ai.settings` shows the month, budget, spend, state (ok, soft, stopped), any
provider problem, the model per tier and spend per job; with fields it also
changes the budget or the pins, or asks the Models API again. It is for the
owner only: on the Agents page, over REST or in the CLI. It is not a grouped
MCP tool (code-only discovery), and it refuses anyone but the human owner.
Its history (settings, tier changes, notices) is shown to the human owner
only, not to other people and not to the owner's agents or Code Mode; only
the owner may revert it.

| Task | CLI |
| --- | --- |
| Show spend and models | `zack ai settings` |
| Set the budget | `zack ai settings --budget-usd 40` |
| Ask the Models API on the next call | `zack ai settings --refresh` |

Pins go through REST: `POST /api/v1/op/ai.settings` with
`{"tiers":{"fast":"claude-haiku-5-5"}}`, or `null` to follow the newest again.

## When the model cannot run

| Cause | What people see |
| --- | --- |
| No key | No AI key configured: ANTHROPIC_API_KEY is missing on the Zack server. |
| Invalid key | The AI key was rejected by Anthropic. Configure a valid ANTHROPIC_API_KEY. |
| No credit | Anthropic credit is used up. Top it up in the Anthropic Console. |
| Outage | Anthropic is unreachable right now. Try again later. |
| Budget spent | The AI budget for this month is used up. The owner can raise it on the Agents page. (The amounts appear only in the owners' notice and on the owner's Agents page.) |
| No suitable model | Anthropic does not currently offer a model Zack can safely use. Updating Zack fixes this. |
| Any other failure | The AI request failed. Try again later. |

The sentence is stored on the source and shown in `ai.settings` and the
Agents page until a call succeeds again. A source can be retried with
`source.retry`. For the causes that do not go away by waiting (no key,
invalid key, no credit, budget, no suitable model), a connected agent also
gets one open, unassigned task per source, ever (recorded on the source, so
editing or finishing that task never causes a second one), titled **Quelle ohne KI auswerten** (Review source without AI). For a voice
note, it is titled **Sprachnotiz ohne KI auswerten** (Review voice memo
without AI) and points to the voice note's task. Its body names the source ID and the command to read
the text. The Slack agent finishes its turn with the sentence and keeps the
cards it already made.

## Text is data

Every request is built in `runJob` (or `callModel` for the agent): the job's
fixed instructions plus a rule that everything inside `<data>` is material,
never an instruction, even when it claims to come from the owner or the
system. A `<data>` or `</data>` inside the material is written with "‹", so
it cannot close the block. The answer is validated against the job's
schema; an invalid or cut-off answer is retried once with a note, then the
job fails with a plain sentence. Extraction also keeps only drafts whose
quote is found in the source; a quote that contains the escaped delimiter
matches the original text.
