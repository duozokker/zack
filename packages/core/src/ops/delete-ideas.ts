import { and, eq, inArray, isNotNull, or } from "drizzle-orm";
import { z } from "zod";
import * as s from "../db/schema.ts";
import { forbidden, found } from "../errors.ts";
import { defineOp, type RunContext } from "./define.ts";
import {
  planPortfolioReferences,
  portfolioDependencies,
} from "./delete-portfolio.ts";
import { blocked, counted, Deletion, dryRun } from "./deletion.ts";
import { getIdea, human, ideaRef, owner, recordId, slug } from "./fields.ts";

const ids = (rows: { id: string }[]) => rows.map(({ id }) => id);

async function detachTasks(
  ctx: RunContext,
  plan: Deletion,
  ideaId: string | null,
  experiments: string[],
) {
  const tasks = await ctx.db.query.task.findMany({
    where: or(
      ideaId ? eq(s.task.ideaId, ideaId) : undefined,
      inArray(s.task.experimentId, experiments),
    ),
  });
  plan.add(
    "moved",
    "tasks detached from idea or experiment",
    tasks.map(({ num }) => `Z-${num}`),
    async () => {
      for (const task of tasks)
        await ctx.audit.update("task", task, {
          ideaId: task.ideaId === ideaId ? null : task.ideaId,
          experimentId: experiments.includes(task.experimentId ?? "")
            ? null
            : task.experimentId,
        });
    },
  );
}

const ideaDelete = defineOp({
  name: "idea.delete",
  mcp: "code-only",
  summary:
    "Human only. Delete an archived idea and its discussion, evidence and experiments. Linked tasks are kept. Preview with dryRun.",
  kind: "destructive",
  positional: ["id"],
  input: z.strictObject({ id: ideaRef, dryRun }),
  async handler(ctx, { id, dryRun }) {
    human(ctx);
    const idea = await getIdea(ctx, id);
    const label = `I-${idea.num}`;
    if (!idea.archivedAt)
      blocked(
        "Archive the idea first.",
        [counted("ideas", [label])],
        [{ op: "idea.archive", input: { id: label } }],
      );
    // Never reveal the existence of a private ballot through an idea preview.
    const [closedBallots, openRound] = await Promise.all([
      ctx.db
        .selectDistinct({ id: s.ideaRound.id })
        .from(s.ideaRound)
        .innerJoin(s.ideaRoundVote, eq(s.ideaRoundVote.roundId, s.ideaRound.id))
        .where(
          and(
            eq(s.ideaRoundVote.ideaId, idea.id),
            isNotNull(s.ideaRound.closedAt),
          ),
        ),
      ctx.db.query.ideaRound.findFirst({
        where: (r, { isNull }) => isNull(r.closedAt),
      }),
    ]);
    if (openRound)
      blocked(
        "Close the current round before deleting ideas.",
        [counted("open voting rounds", [openRound.id])],
        [{ op: "idea.round.close", input: { id: openRound.id } }],
      );
    if (closedBallots.length)
      blocked(
        "This idea is part of revealed results. Keep it archived or remove the entire round.",
        [counted("revealed voting rounds", ids(closedBallots))],
        closedBallots.slice(0, 5).map(({ id }) => ({
          op: "idea.round.delete",
          input: { id, dryRun: true },
        })),
      );
    const [experiments, comments, assumptions] = await Promise.all([
      ctx.db.query.experiment.findMany({
        where: eq(s.experiment.ideaId, idea.id),
      }),
      ctx.db.query.ideaComment.findMany({
        where: eq(s.ideaComment.ideaId, idea.id),
      }),
      ctx.db.query.assumption.findMany({
        where: eq(s.assumption.ideaId, idea.id),
      }),
    ]);
    const plan = new Deletion(ctx, idea.id, dryRun);
    await detachTasks(ctx, plan, idea.id, ids(experiments));
    plan.remove(
      "inbox_item",
      await ctx.db.query.inboxItem.findMany({
        where: or(
          eq(s.inboxItem.ideaId, idea.id),
          inArray(s.inboxItem.experimentId, ids(experiments)),
          inArray(s.inboxItem.ideaCommentId, ids(comments)),
        ),
      }),
    );
    plan.remove("idea_comment", comments);
    plan.remove(
      "evidence",
      await ctx.db.query.evidence.findMany({
        where: eq(s.evidence.ideaId, idea.id),
      }),
    );
    plan.remove("experiment", experiments);
    plan.remove("assumption", assumptions);
    plan.remove(
      "idea_vote",
      await ctx.db.query.ideaVote.findMany({
        where: eq(s.ideaVote.ideaId, idea.id),
      }),
    );
    plan.remove(
      "idea_rating",
      await ctx.db.query.ideaRating.findMany({
        where: eq(s.ideaRating.ideaId, idea.id),
      }),
    );
    const keys = [`idea:${idea.id}`];
    await planPortfolioReferences(
      ctx,
      plan,
      keys,
      await portfolioDependencies(ctx, keys),
    );
    plan.remove("idea", [idea], () => label);
    return plan.finish(`Deleted idea ${label}.`, {
      entity: "idea",
      id: idea.id,
    });
  },
});

const experimentDelete = defineOp({
  name: "experiment.delete",
  mcp: "code-only",
  summary:
    "Human only. Delete an experiment while keeping its evidence and generated tasks, detached from the experiment. Preview with dryRun.",
  kind: "destructive",
  positional: ["id"],
  input: z.strictObject({ id: recordId, dryRun }),
  async handler(ctx, { id, dryRun }) {
    human(ctx);
    const row = found(
      await ctx.db.query.experiment.findFirst({
        where: eq(s.experiment.id, id),
      }),
      "Experiment",
    );
    const plan = new Deletion(ctx, id, dryRun);
    await detachTasks(ctx, plan, null, [id]);
    const evidence = await ctx.db.query.evidence.findMany({
      where: eq(s.evidence.experimentId, id),
    });
    plan.add(
      "moved",
      "evidence detached from experiment",
      ids(evidence),
      async () => {
        for (const item of evidence)
          await ctx.audit.update("evidence", item, { experimentId: null });
      },
    );
    plan.remove(
      "inbox_item",
      await ctx.db.query.inboxItem.findMany({
        where: eq(s.inboxItem.experimentId, id),
      }),
    );
    plan.remove("experiment", [row], ({ title }) => title);
    return plan.finish("Deleted experiment.", { entity: "experiment", id });
  },
});

const ideaCommentDelete = defineOp({
  name: "idea.comment.delete",
  summary:
    "Remove an idea comment you authored or remove one as workspace owner. Preview with dryRun.",
  kind: "destructive",
  positional: ["id"],
  input: z.strictObject({ id: recordId, dryRun }),
  async handler(ctx, { id, dryRun }) {
    const row = found(
      await ctx.db.query.ideaComment.findFirst({
        where: eq(s.ideaComment.id, id),
      }),
      "Idea comment",
    );
    if (row.authorId !== ctx.actor.id) owner(ctx);
    if (ctx.actor.kind === "agent" && row.resolvedAt)
      forbidden("Only humans can remove resolved comments.");
    const plan = new Deletion(ctx, id, dryRun);
    plan.remove(
      "inbox_item",
      await ctx.db.query.inboxItem.findMany({
        where: eq(s.inboxItem.ideaCommentId, id),
      }),
    );
    plan.remove("idea_comment", [row]);
    return plan.finish("Deleted idea comment.", { entity: "idea_comment", id });
  },
});

const roundDelete = defineOp({
  name: "idea.round.delete",
  mcp: "code-only",
  summary:
    "Owner only. Delete an entire revealed voting round. Preview with dryRun.",
  kind: "destructive",
  positional: ["id"],
  input: z.strictObject({ id: recordId, dryRun }),
  async handler(ctx, { id, dryRun }) {
    owner(ctx);
    const round = found(
      await ctx.db.query.ideaRound.findFirst({ where: eq(s.ideaRound.id, id) }),
      "Voting round",
    );
    if (!round.closedAt)
      blocked(
        "Close and reveal the round first.",
        [counted("voting rounds", [id])],
        [{ op: "idea.round.close", input: { id } }],
      );
    const plan = new Deletion(ctx, id, dryRun);
    plan.remove(
      "idea_round_vote",
      await ctx.db.query.ideaRoundVote.findMany({
        where: eq(s.ideaRoundVote.roundId, id),
      }),
      () => "revealed ballot",
    );
    plan.remove("idea_round", [round]);
    return plan.finish("Deleted revealed voting round.", {
      entity: "idea_round",
      id,
    });
  },
});

const ideaUnrate = defineOp({
  name: "idea.unrate",
  summary: "Remove your rating of an idea. Preview with dryRun.",
  kind: "destructive",
  positional: ["id"],
  input: z.strictObject({ id: ideaRef, dryRun }),
  async handler(ctx, { id, dryRun }) {
    const idea = await getIdea(ctx, id);
    const plan = new Deletion(ctx, idea.id, dryRun);
    plan.remove(
      "idea_rating",
      await ctx.db.query.ideaRating.findMany({
        where: and(
          eq(s.ideaRating.ideaId, idea.id),
          eq(s.ideaRating.actorId, ctx.actor.id),
        ),
      }),
    );
    return plan.finish("Removed idea rating.");
  },
});

const playbookDelete = defineOp({
  name: "playbook.delete",
  mcp: "code-only",
  summary:
    "Human only. Delete an archived custom playbook and keep the experiments that used it. Preview with dryRun.",
  kind: "destructive",
  positional: ["slug"],
  input: z.strictObject({ slug, dryRun }),
  async handler(ctx, { slug, dryRun }) {
    human(ctx);
    const row = found(
      await ctx.db.query.playbook.findFirst({
        where: eq(s.playbook.slug, slug),
      }),
      "Playbook",
    );
    if (row.builtIn) forbidden("Built-in playbooks can be archived.");
    if (!row.archivedAt)
      blocked(
        "Archive the playbook first.",
        [counted("playbooks", [slug])],
        [{ op: "playbook.archive", input: { slug } }],
      );
    const experiments = await ctx.db.query.experiment.findMany({
      where: eq(s.experiment.playbookId, row.id),
    });
    const plan = new Deletion(ctx, row.id, dryRun);
    plan.add(
      "moved",
      "experiments detached from playbook",
      ids(experiments),
      async () => {
        for (const item of experiments)
          await ctx.audit.update("experiment", item, { playbookId: null });
      },
    );
    plan.remove("playbook", [row], () => slug);
    return plan.finish("Deleted playbook.");
  },
});

export const deleteIdeaOps = [
  ideaDelete,
  experimentDelete,
  ideaCommentDelete,
  roundDelete,
  ideaUnrate,
  playbookDelete,
] as const;
