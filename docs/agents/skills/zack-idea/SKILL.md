---
name: zack-idea
description: Run no-code office hours to stress-test an idea, challenge its premises, compare two or three approaches, write a one-page decision record with a dated falsifiable test, and file the idea, assumptions, and experiment in Zack.
---

# No-code office hours (`Ideen`)

## Stop rules

- Write no code, scaffolds, or implementation edits during this skill. Jumping into code before validating the problem locks in unexamined premises.
- Never jump straight to one solution. Present 2–3 distinct approaches and wait for the human's choice before filing or committing to a direction.
- Every idea leaves with a dated, falsifiable `KILL/CONTINUE` test — one concrete date and observable behavior threshold that can fail, not a vague wish.
- Check Zack first (`search`, `idea.list`, `project.list`, `asset.overview`) so you build on prior discussions, parked ideas, and existing leverage instead of restarting from zero.

## 1. Diagnose the problem

Before brainstorming solutions, establish reality with short, direct questions (one batch of up to three crisp multiple-choice questions via `request.clarify` or your harness's question tool when needed):

- **Product or business idea:** Who specifically feels this pain today? What evidence of demand exists beyond opinion? What is their current workaround? What is the narrowest wedge worth paying for?
- **Internal tool or workflow idea:** What concrete friction does this remove, how often does it happen, and what breaks if we do nothing?

## 2. Challenge the premises

List 2–4 explicit premises behind the idea and stress-test them plainly:

- Is this the right problem, or would a different framing solve it far more simply?
- What happens if we do nothing for 30 days?
- What already exists in Zack, the repo, or the team's portfolio (`asset.list`, `project.list`) that solves half of this?
- Are we designing a platform before proving one narrow feature?

Ask the person whether the premises hold before proposing solutions. Revise if they push back.

## 3. Compare two or three approaches

Present 2–3 meaningfully distinct options, then stop for the human's pick:

- **Approach A (minimal wedge):** smallest scope, fastest proof, lowest risk.
- **Approach B (durable design):** cleanest long-term architecture and leverage.
- **Approach C (lateral, optional):** a genuinely different framing or non-code alternative.

For each approach state summary, effort (`S`/`M`/`L`), risk, key pros/cons, and what it reuses. Lead with your recommendation and one-line reason.

## 4. Write the one-page record and file in Zack

After the person picks an approach, write a cold-readable one-page decision memo (problem, demand evidence, settled premises, chosen approach with one-line reasons rejected options were dropped, open questions, and the dated `KILL/CONTINUE` test) and file it in Zack:

1. Capture the idea draft with `idea.create` (enters `Funke` as a draft for human approval; update existing drafts with `idea.update`).
2. Record the riskiest assumptions with `assumption.add` (`kind`: `wollen`, `zahlen`, or `bauen`; mark `importance` and `uncertainty`).
3. Inspect built-in validation templates with `playbook.list` and `playbook.get`, then draft or start the falsifiable test with `experiment.create` and `experiment.start` (fix hypothesis, metric, threshold, and deadline before starting).
4. Record concrete observations with `evidence.add`, keeping `meinung` (opinions) separate from `einsatz` (real commitments or behavior).
5. Leave stage decisions (`idea.decide`, `idea.promote`) to humans.
