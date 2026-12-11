# Ideas

<!-- operations: idea assumption experiment evidence playbook -->

The **Ideen** (Ideas) area is where a small B2B software team captures product ideas in under 15 seconds, tests the riskiest assumption cheaply, records evidence honestly, and ends every idea in a decision that stays searchable.

## The method

Building with coding agents is nearly free; collecting half-built prototypes nobody pays for is the trap. Every idea follows four short rules:

1. **Capture fast, enrich later.** A title (and optional one or two sentences) puts an idea (`I-12`) on the **Wand** (Board) in stage `funke` (Spark). Duplicate hints surface similar existing or dropped ideas while typing.
2. **Test the riskiest assumption next.** Each idea lists assumptions tagged by kind (`wollen`, demand, `zahlen`, willingness to pay, or `bauen`, feasibility), importance and uncertainty (each `hoch` or `niedrig`, high or low). The highest-importance, highest-uncertainty open assumption is flagged as **riskiest**.
3. **Fix the threshold before starting, distinguish opinions from commitments.** Start an experiment from a reusable playbook (`Vorlage`) with a hypothesis (at least X% of Y do Z), metric, time box, and pass threshold fixed at start (later threshold edits are logged). Evidence (`Beleg`) is explicitly marked **Meinung** (polite words) or **Einsatz** (money, calendar time, intro, real data). Only **Einsatz** counts as strong.
4. **End in a remembered decision.** Humans decide `bauen` (promotes to a project with permanent link back to the idea and its evidence), `geparkt` or `verworfen`. A reason and a learning are kept with the decision when given; a parked idea can also keep a trigger for revisiting it.

Stages: `funke` → `auswahl` → `validierung` → `bauen | geparkt | verworfen`. Keep at most three ideas in `validierung` at once.

## Built-in playbooks (`Vorlagen`)

Nine playbooks ship out of the box and generate real Zack tasks with assignees and day offsets when an experiment starts:

| Slug | Name in the German interface | Typical duration | Highlights |
| --- | --- | --- | --- |
| `grundausstattung` | Grundausstattung | 2–3 days | Domain, landing page with price + CTA, contact, cookieless analytics, double-opt-in waitlist, Impressum/Datenschutz. |
| `markt-wettbewerbscheck` | Markt- und Wettbewerbscheck | 2–4 hours | Agent-led competitor/review/demand research + 15-min human review naming wedge & riskiest assumption. |
| `bekannte-fragen` | Bekannte fragen | 5–10 days | 8–10 problem-first calls from warm network (no pitching); pass: ≥ 6/10 problem + ≥ 3 commitments. |
| `landingpage-test` | Landingpage-Test | 7–14 days | Visible price, 250+ targeted visitors, 24h follow-up; pass: ≥ 5 % cold / 15 % warm sign-ups, ≥ 20 % replies. |
| `anzeigen-preistest` | Anzeigen- und Preistest | 7–14 days | 2–3 ad angles, real price with "Pilot anfragen", honest reveal + 3 questions, fixed budget. |
| `email-outreach` | E-Mail-Outreach | 10–14 days | Small list, plain-text mail with one question + 2 follow-ups. Carries UWG § 7 notice (general info, not legal advice). |
| `cold-calling-b2b` | Cold Calling (B2B) | 3–5 days | 50–100 companies with documented reason of presumed interest, 2–3 blocks. Carries UWG § 7 notice. |
| `prototyp-48h` | Prototyp in 48 Stunden | 3–5 days (at most 2 days of coding) | One screen or risky tech piece + 5–8 live demos. Asks whether to test demand first unless demand evidence exists or riskiest assumption is `bauen` (overridable). |
| `vorverkauf-pilot` | Vorverkauf / Pilot | 2–4 weeks | One-page pilot offer, 3–5 paying customers across two rounds. |

Teams can copy, customize, create, and archive playbooks (`playbook.*`).

## Operations

Get the workflow examples in the [Ideen skill reference](agents/skill/references/ideen.md).
Use the live operation schemas for the following operations. The MCP groups are
`zack_idea` and `zack_experiment`.

- **Idea**: create, list, get, update, stage, vote, unvote, rate, decide, reopen,
  archive, approve, reject and promote. Use the full operation name as the
  MCP action for idea comments, suggestions and rounds.
- **Assumptions**: add, update and remove via full assumption actions in the idea tool.
- **Experiments**: create a draft, start it, update a test, conclude it, or list by state
  or due date. Use the full evidence operation name in the experiment tool to record,
  revise, remove, or list evidence.
- **Playbooks**: use Code Mode or the CLI to list, read, create, update, copy,
  archive, or delete templates.

Agent ideas start as Funke drafts. Ask a human to approve the draft before
presenting it as a picked idea. Agent edits to approved idea text become
suggestions. Humans decide, promote, or manage playbooks. Close a timed voting
round to reveal totals. Until then, round status shows only your own ballots.
The deadline stops new ballots; a human still needs to close the round.

Pin the hypothesis, metric, threshold and deadline before a test. Starting
with a playbook generates linked tasks. On a running experiment, threshold
changes are logged. Conclude with the observed result, outcome and learning.
Use **Meinung** (Opinion) for desk research and **Einsatz** (Commitment) for time, money, introductions or data someone has committed.

A decision takes one click. A reason, a learning and a revisit trigger are
optional and kept with the decision when given. Use `idea.promote` once a human
decides to build. Promotion links back to the idea and moves open linked tasks.

## Inbox & Transcripts

- **Due experiments**: `sweep` creates an `experiment_due` card (**Experiment auswerten**, Review experiment) for the owner when `dueOn <= today`.
- **Parked ideas**: `sweep` creates an `idea_revisit` card (**Wieder ansehen?**, Revisit?) when a parked idea's `revisitOn <= today`.
- **Transcripts**: `source.ingest` extracts voiced product ideas as `draft: true` suggestions in stage `funke` with verbatim quotes, delivered to the uploader's Inbox (`idea_draft`) for one-click approval or dismissal.
