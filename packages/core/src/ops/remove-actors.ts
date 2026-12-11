import { and, eq, inArray, isNull, notInArray, or } from "drizzle-orm";
import { z } from "zod";
import { isAreaOn, readAreas } from "../areas.ts";
import { visibleInboxAreas } from "../db/inbox.ts";
import { recordIsVisible } from "../db/record-areas.ts";
import * as s from "../db/schema.ts";
import { forbidden, found, validation } from "../errors.ts";
import { disconnect } from "./connections.ts";
import { type Actor, defineOp, type RunContext } from "./define.ts";
import { blocked, counted, Deletion, dryRun } from "./deletion.ts";
import { actorRef, getActor, human, notify, owner, stamp } from "./fields.ts";

import { rerouteUnavailableHandoffs } from "./requests.ts";
import { draftRecipient, moveDraft } from "./tasks.ts";

const taskRef = (task: { num: number }) => `Z-${task.num}`;

async function assignmentPlan(
  ctx: RunContext,
  plan: Deletion,
  ids: string[],
  assignee: Actor | null,
) {
  const tasks = await ctx.db.query.task.findMany({
    where: and(
      inArray(s.task.assigneeId, ids),
      notInArray(s.task.status, ["done", "trash"]),
    ),
  });
  const retained = await ctx.db.query.task.findMany({
    where: and(
      inArray(s.task.assigneeId, ids),
      inArray(s.task.status, ["done", "trash"]),
    ),
  });
  const weeks = await ctx.db.query.timeWeek.findMany({
    columns: { id: true },
    where: inArray(s.timeWeek.actorId, ids),
  });
  const cards = await ctx.db
    .select()
    .from(s.inboxItem)
    .where(
      and(
        visibleInboxAreas(await readAreas(ctx.db)),
        or(
          inArray(s.inboxItem.actorId, ids),
          and(
            eq(s.inboxItem.kind, "approval"),
            inArray(
              s.inboxItem.taskId,
              tasks
                .filter(({ status }) => status === "review" && !assignee)
                .map(({ id }) => id),
            ),
          ),

          inArray(
            s.inboxItem.timeWeekId,
            weeks.map(({ id }) => id),
          ),
          and(
            inArray(
              s.inboxItem.taskId,
              tasks.map(({ id }) => id),
            ),
            inArray(s.inboxItem.kind, [
              "assigned",
              "answer",
              "draft",
              "expiry",
            ]),
          ),
        ),
      ),
    );
  plan.remove("inbox_item", cards);
  plan.add("moved", "task", tasks.map(taskRef), async () => {
    for (const task of tasks) {
      // The same rule as task.assign: the draft takes its new role's expiry
      // and goes to that role's recipient.
      const { expiresAt } = await moveDraft(ctx, task, {
        status: task.status,
        sourceId: task.sourceId,
        assignee,
      });
      const updated = await ctx.audit.update("task", task, {
        assigneeId: assignee?.id ?? null,
        expiresAt,
        status:
          task.status === "doing" || (task.status === "review" && !assignee)
            ? "todo"
            : task.status,
        plannedOn: assignee ? task.plannedOn : null,
        updatedAt: stamp(ctx),
      });
      if (updated.status === "draft") {
        const recipient = await draftRecipient(ctx, updated);
        await notify(
          ctx,
          updated,
          "draft",
          ids.includes(recipient) ? ctx.actor.id : recipient,
        );
      } else if (assignee && updated.status !== "review") {
        await notify(ctx, updated, "assigned", assignee.id);
        if (updated.options?.length && !updated.answer)
          await notify(ctx, updated, "answer", assignee.id);
      }
      if (
        updated.status === "backlog" &&
        cards.some(
          ({ kind, taskId, clearedAt }) =>
            kind === "expiry" && taskId === task.id && !clearedAt,
        )
      )
        await notify(ctx, updated, "expiry", assignee?.id ?? ctx.actor.id);
    }
  });
  plan.add("kept", "task", retained.map(taskRef));
  const ideasOn = await isAreaOn(ctx.db, "ideas");
  const [ideas, experiments, routines] = await Promise.all([
    ideasOn
      ? ctx.db.query.idea.findMany({
          where: and(inArray(s.idea.ownerId, ids), isNull(s.idea.archivedAt)),
        })
      : [],
    ideasOn
      ? ctx.db.query.experiment.findMany({
          where: and(
            inArray(s.experiment.ownerId, ids),
            notInArray(s.experiment.state, ["beendet"]),
          ),
        })
      : [],
    ctx.db.query.routine.findMany({
      where: and(
        inArray(s.routine.assigneeId, ids),
        isNull(s.routine.removedAt),
      ),
    }),
  ]);
  plan.add(
    "moved",
    "idea owners",
    ideas.map(({ num }) => `I-${num}`),
    async () => {
      for (const idea of ideas)
        await ctx.audit.update("idea", idea, { ownerId: assignee?.id ?? null });
    },
  );
  plan.add(
    "moved",
    "experiment owners",
    experiments.map(({ id }) => id),
    async () => {
      for (const experiment of experiments)
        await ctx.audit.update("experiment", experiment, {
          ownerId: assignee?.id ?? null,
        });
    },
  );
  plan.add(
    assignee ? "moved" : "deleted",
    "routine",
    routines.map(({ title }) => title),
    async () => {
      for (const routine of routines)
        await ctx.audit.update(
          "routine",
          routine,
          assignee ? { assigneeId: assignee.id } : { removedAt: stamp(ctx) },
        );
    },
  );
  const assignments = new Set([
    ...tasks.map(({ id }) => id),
    ...ideas.map(({ id }) => id),
    ...experiments.map(({ id }) => id),
    ...(assignee ? routines.map(({ id }) => id) : []),
  ]);
  return assignments;
}

async function credentials(ctx: RunContext, plan: Deletion, ids: string[]) {
  const tokens = await ctx.db.query.apiToken.findMany({
    where: inArray(s.apiToken.actorId, ids),
  });
  plan.remove("api_token", tokens, undefined, true);
  if (tokens.length)
    plan.irreversible(
      "API tokens are revoked permanently. Create new tokens after restoring access.",
    );
  const connections = await ctx.db.query.agentConnection.findMany({
    where: and(
      or(
        inArray(s.agentConnection.agentId, ids),
        inArray(s.agentConnection.ownerId, ids),
      ),
      isNull(s.agentConnection.revokedAt),
    ),
  });
  plan.add(
    "deleted",
    "agent connection",
    connections.map(({ id }) => id),
    async () => {
      for (const connection of connections) await disconnect(ctx, connection);
    },
  );
  if (connections.length)
    plan.irreversible(
      "Agent connections end permanently. Connect the agent again after restoring access.",
    );
}

async function ensureIdle(ctx: RunContext, people: Actor[], agents: Actor[]) {
  const [timers, runs, processing] = await Promise.all([
    ctx.db.query.timeEntry.findMany({
      where: and(
        inArray(
          s.timeEntry.actorId,
          people.map(({ id }) => id),
        ),
        isNull(s.timeEntry.endedAt),
      ),
    }),
    ctx.db.query.agentRun.findMany({
      where: and(
        inArray(
          s.agentRun.agentId,
          agents.map(({ id }) => id),
        ),
        eq(s.agentRun.state, "running"),
      ),
    }),
    ctx.db.query.source.findMany({
      columns: { id: true },
      where: and(
        eq(s.source.status, "processing"),
        inArray(
          s.source.createdBy,
          [...people, ...agents].map(({ id }) => id),
        ),
      ),
    }),
  ]);
  if (timers.length || runs.length || processing.length)
    blocked(
      "Stop timers, settle active runs and wait for extraction before removing access.",
      [
        ...(timers.length
          ? [
              counted(
                "running timer",
                timers.map(({ id }) => id),
              ),
            ]
          : []),
        ...(runs.length
          ? [
              counted(
                "active run",
                runs.map(({ id }) => id),
              ),
            ]
          : []),
        ...(processing.length
          ? [
              counted(
                "processing sources",
                processing.map(({ id }) => id),
              ),
            ]
          : []),
      ],
      [
        ...timers.slice(0, 5).map(({ id, actorId }) => ({
          op: "time.stop",
          input: {
            id,
            actor: people.find((person) => person.id === actorId)?.handle,
          },
        })),
        ...runs
          .slice(0, 5)
          .map(({ id }) => ({ op: "run.cancel", input: { id } })),
        ...processing
          .slice(0, 5)
          .map(({ id }) => ({ op: "source.get", input: { id } })),
      ],
    );
}

export async function actorHistory(
  ctx: RunContext,
  id: string,
  reassigned: Set<string>,
) {
  const rows = await Promise.all([
    ctx.db.query.task.findMany({
      where: or(
        eq(s.task.assigneeId, id),
        eq(s.task.creatorId, id),
        eq(s.task.askedBy, id),
        eq(s.task.answerBy, id),
        eq(s.task.approvedBy, id),
      ),
    }),
    ctx.db.query.comment.findMany({
      columns: { id: true },
      where: or(eq(s.comment.authorId, id), eq(s.comment.resolvedBy, id)),
    }),
    ctx.db.query.event.findMany({
      columns: { id: true },
      where: eq(s.event.actorId, id),
    }),
    ctx.db.query.timeEntry.findMany({
      columns: { id: true },
      where: or(eq(s.timeEntry.actorId, id), eq(s.timeEntry.createdBy, id)),
    }),
    ctx.db.query.timeWeek.findMany({
      columns: { id: true },
      where: or(eq(s.timeWeek.actorId, id), eq(s.timeWeek.decidedBy, id)),
    }),
    ctx.db.query.project.findMany({
      columns: { id: true },
      where: eq(s.project.statusBy, id),
    }),
    ctx.db.query.source.findMany({
      columns: { id: true },
      where: eq(s.source.createdBy, id),
    }),
    ctx.db.query.taskLink.findMany({
      columns: { id: true },
      where: eq(s.taskLink.createdBy, id),
    }),
    ctx.db.query.doc.findMany({
      columns: { id: true },
      where: or(eq(s.doc.createdBy, id), eq(s.doc.updatedBy, id)),
    }),
    ctx.db.query.docVersion.findMany({
      columns: { id: true },
      where: eq(s.docVersion.actorId, id),
    }),
    ctx.db.query.timelineEntry.findMany({
      columns: { id: true },
      where: eq(s.timelineEntry.actorId, id),
    }),
    ctx.db.query.file.findMany({
      columns: { id: true },
      where: eq(s.file.createdBy, id),
    }),
    ctx.db.query.agentRun.findMany({
      columns: { id: true },
      where: eq(s.agentRun.agentId, id),
    }),
    ctx.db.query.agentAction.findMany({
      columns: { id: true },
      where: or(eq(s.agentAction.actorId, id), eq(s.agentAction.decidedBy, id)),
    }),
    ctx.db.query.idea.findMany({
      columns: { id: true },
      where: or(
        eq(s.idea.creatorId, id),
        eq(s.idea.decidedBy, id),
        and(eq(s.idea.ownerId, id), notInArray(s.idea.id, [...reassigned])),
      ),
    }),
    ctx.db.query.experiment.findMany({
      columns: { id: true },
      where: or(
        eq(s.experiment.creatorId, id),
        eq(s.experiment.thresholdChangedBy, id),
        and(
          eq(s.experiment.ownerId, id),
          notInArray(s.experiment.id, [...reassigned]),
        ),
      ),
    }),
    ctx.db.query.routine.findMany({
      columns: { id: true },
      where: or(
        eq(s.routine.createdBy, id),
        eq(s.routine.textBy, id),
        eq(s.routine.scheduledBy, id),
        and(
          eq(s.routine.assigneeId, id),
          notInArray(s.routine.id, [...reassigned]),
        ),
      ),
    }),
    ctx.db.query.ideaVote.findMany({
      columns: { id: true },
      where: eq(s.ideaVote.actorId, id),
    }),
    ctx.db.query.ideaRating.findMany({
      columns: { id: true },
      where: eq(s.ideaRating.actorId, id),
    }),
    ctx.db.query.ideaRound.findMany({
      columns: { id: true },
      where: or(eq(s.ideaRound.createdBy, id), eq(s.ideaRound.closedBy, id)),
    }),
    // Do not expose ballot IDs in removal previews.
    ctx.db.query.ideaRoundVote.findMany({
      columns: { id: true },
      where: eq(s.ideaRoundVote.actorId, id),
    }),
    ctx.db.query.ideaComment.findMany({
      columns: { id: true },
      where: or(
        eq(s.ideaComment.authorId, id),
        eq(s.ideaComment.resolvedBy, id),
      ),
    }),
    ctx.db.query.assumption.findMany({
      columns: { id: true },
      where: eq(s.assumption.creatorId, id),
    }),
    ctx.db.query.evidence.findMany({
      columns: { id: true },
      where: eq(s.evidence.creatorId, id),
    }),
    ctx.db.query.playbook.findMany({
      columns: { id: true },
      where: eq(s.playbook.creatorId, id),
    }),
    ctx.db.query.asset.findMany({
      columns: { id: true },
      where: or(eq(s.asset.createdBy, id), eq(s.asset.textBy, id)),
    }),
    ctx.db.query.win.findMany({
      where: or(eq(s.win.createdBy, id), eq(s.win.textBy, id)),
    }),
    ctx.db.query.assetMetric.findMany({
      columns: { id: true },
      where: eq(s.assetMetric.createdBy, id),
    }),
    ctx.db.query.portfolioLink.findMany({
      where: eq(s.portfolioLink.createdBy, id),
    }),
    ctx.db.query.request.findMany({
      where: or(
        eq(s.request.ownerId, id),
        eq(s.request.requesterId, id),
        eq(s.request.targetId, id),
        eq(s.request.reviewerId, id),
      ),
    }),
    ctx.db.query.portfolioSuggestion.findMany({
      where: or(
        eq(s.portfolioSuggestion.authorId, id),
        eq(s.portfolioSuggestion.recipientId, id),
        eq(s.portfolioSuggestion.resolvedBy, id),
      ),
    }),
    ctx.db.query.meetingConnection.findMany({
      columns: { id: true },
      where: eq(s.meetingConnection.createdBy, id),
    }),
    ctx.db.query.meetingSeries.findMany({
      columns: { id: true },
      where: or(
        eq(s.meetingSeries.filedBy, id),
        eq(s.meetingSeries.ownerId, id),
      ),
    }),
    ctx.db.query.meetingProposal.findMany({
      columns: { id: true },
      where: eq(s.meetingProposal.decidedBy, id),
    }),
    // Their meetings stay theirs (private) until deleted.
    ctx.db.query.meeting.findMany({
      columns: { id: true },
      where: eq(s.meeting.ownerId, id),
    }),
    // Ended connections stay as the record of who approved which agent.
    ctx.db.query.agentConnection.findMany({
      columns: { id: true },
      where: or(
        eq(s.agentConnection.agentId, id),
        eq(s.agentConnection.ownerId, id),
      ),
    }),
  ]);
  const [tasks, ...rest] = rows;
  const areas = await readAreas(ctx.db);
  const refs = [
    "comment",
    "event",
    "time_entry",
    "time_week",
    "project",
    "source",
    "task_link",
    "doc",
    "doc_version",
    "timeline",
    "file",
    "agent_run",
    "agent_action",
    "idea",
    "experiment",
    "routine",
    "idea_vote",
    "idea_rating",
    "idea_round",
    "idea_round_vote",
    "idea_comment",
    "assumption",
    "evidence",
    "playbook",
    "asset",
    "win",
    "asset_metric",
    "portfolio_link",
    "request",
    "portfolio_suggestion",
    "meeting_connection",
    "meeting_series",
    "meeting_proposal",
    "meeting",
    "agent_connection",
  ];
  return [
    {
      kind: "task history",
      refs: tasks
        .filter(
          (task) =>
            !reassigned.has(task.id) ||
            [
              task.creatorId,
              task.askedBy,
              task.answerBy,
              task.approvedBy,
            ].includes(id),
        )
        .map(taskRef),
    },
    ...(await Promise.all(
      rest.map(async (items, i) => ({
        kind: refs[i],
        hasReferences: items.length > 0,
        refs: (
          await Promise.all(
            items.map(async (row) =>
              (await recordIsVisible(ctx.db, areas, refs[i], row))
                ? row.id
                : null,
            ),
          )
        ).filter((id) => id !== null),
      })),
    )),
  ];
}

async function removeActor(
  ctx: RunContext,
  plan: Deletion,
  actor: Actor,
  reassigned: Set<string>,
  retainedIntegration = false,
) {
  const history = await actorHistory(ctx, actor.id, reassigned);
  for (const { kind, refs } of history)
    if (kind !== "idea_round_vote") plan.add("kept", kind, refs);
  const areas = await readAreas(ctx.db);
  const items = await ctx.db
    .select()
    .from(s.inboxItem)
    .where(eq(s.inboxItem.actorId, actor.id));
  const hiddenInbox = (
    await Promise.all(
      items.map((row) => recordIsVisible(ctx.db, areas, "inbox_item", row)),
    )
  ).some((visible) => !visible);
  const worker = await ctx.db.query.worker.findFirst({
    where: eq(s.worker.agentId, actor.id),
    columns: { id: true },
  });
  if (
    history.some(
      (group) =>
        group.refs.length || ("hasReferences" in group && group.hasReferences),
    ) ||
    retainedIntegration ||
    hiddenInbox ||
    worker ||
    actor.id === ctx.actor.id
  ) {
    plan.add("kept", "former actor", [actor.handle], async () => {
      await ctx.audit.update("actor", actor, {
        disabledAt: actor.disabledAt ?? stamp(ctx),
        removedAt: stamp(ctx),
      });
      if (actor.kind === "agent")
        await rerouteUnavailableHandoffs(ctx, actor.id);
    });
  } else plan.remove("actor", [actor], ({ handle }) => handle);
}

async function accessCleanup(ctx: RunContext, plan: Deletion, actor: Actor) {
  const [login, sessions, devices, slack, pins] = await Promise.all([
    actor.userId
      ? ctx.db.query.user.findFirst({ where: eq(s.user.id, actor.userId) })
      : undefined,
    actor.userId
      ? ctx.db.query.session.findMany({
          columns: { id: true },
          where: eq(s.session.userId, actor.userId),
        })
      : [],
    ctx.db.query.pushSubscription.findMany({
      where: eq(s.pushSubscription.actorId, actor.id),
    }),
    ctx.db.query.slackMember.findFirst({
      where: eq(s.slackMember.actorId, actor.id),
    }),
    ctx.db.query.docPin.findMany({
      where: eq(s.docPin.actorId, actor.id),
    }),
  ]);
  const emails = [
    ...new Set(
      [login?.email, actor.inviteEmail].flatMap((email) =>
        email ? [email.toLowerCase()] : [],
      ),
    ),
  ];
  // An invitation allows the address and points at the person: it goes too.
  plan.remove(
    "invitation",
    await ctx.db.query.invitation.findMany({
      where: eq(s.invitation.actorId, actor.id),
    }),
    ({ email }) => email,
  );
  plan.add(
    "moved",
    "blocked sign-in",
    emails.map(() => actor.handle),
    async () => {
      for (const email of emails)
        await ctx.audit.insert("removed_login", { email });
    },
  );
  plan.add(
    "deleted",
    "session",
    sessions.map(() => actor.handle),
    async () => {
      if (actor.userId)
        await ctx.db
          .delete(s.session)
          .where(eq(s.session.userId, actor.userId));
    },
  );
  if (sessions.length)
    plan.irreversible(
      "Sessions are revoked permanently. Sign in again after access is restored.",
    );
  plan.remove("push_subscription", devices, undefined, true);
  plan.remove("doc_pin", pins);
  if (devices.length)
    plan.irreversible("Push devices must be registered again.");
  const slackOn = await isAreaOn(ctx.db, "slack");
  if (slack && slackOn) {
    plan.add("deleted", "Slack preferences", [actor.handle], () =>
      ctx.db.delete(s.slackMember).where(eq(s.slackMember.actorId, actor.id)),
    );
    plan.irreversible("Slack notification preferences must be set up again.");
  }
  return !!slack && !slackOn;
}

async function activeHuman(
  ctx: RunContext,
  handle: string | undefined,
  removed: Actor,
) {
  if (!handle) return null;
  const actor = await getActor(ctx, handle);
  if (actor.kind !== "human" || actor.id === removed.id)
    validation("Choose a different active human.");
  return actor;
}

const personRemove = defineOp({
  name: "person.remove",
  mcp: "code-only",
  summary:
    "Owner only. Remove a member, revoke credentials, and reassign open tasks to assignee (default: Pinnwand). Transfer agents with transferAgentsTo. Preview with dryRun.",
  kind: "destructive",
  positional: ["handle"],
  input: z.strictObject({
    handle: actorRef,
    assignee: actorRef
      .nullable()
      .optional()
      .describe(
        "Active human to receive open assignments; defaults to Pinnwand.",
      ),
    transferAgentsTo: actorRef
      .optional()
      .describe(
        "Active human to take ownership of agents; otherwise disable them.",
      ),
    dryRun,
  }),
  async handler(ctx, input) {
    owner(ctx);
    const person = found(
      await ctx.db.query.actor.findFirst({
        where: and(
          eq(s.actor.handle, input.handle),
          eq(s.actor.kind, "human"),
          isNull(s.actor.removedAt),
        ),
      }),
      "Person",
    );
    if (person.role === "owner") {
      const another = await ctx.db.query.actor.findFirst({
        where: and(
          eq(s.actor.kind, "human"),
          eq(s.actor.role, "owner"),
          isNull(s.actor.disabledAt),
          notInArray(s.actor.id, [person.id]),
        ),
      });
      if (!another)
        blocked(
          "The last active owner cannot be removed. Ask another workspace owner to take over first.",
          [counted("owner", [person.handle])],
          [],
        );
    }
    const assignee = await activeHuman(
      ctx,
      input.assignee ?? undefined,
      person,
    );
    const transfer = await activeHuman(ctx, input.transferAgentsTo, person);
    const agents = await ctx.db.query.actor.findMany({
      where: eq(s.actor.ownerId, person.id),
    });
    await ensureIdle(ctx, [person], agents);
    const plan = new Deletion(ctx, person.id, input.dryRun);
    const assignments = await assignmentPlan(
      ctx,
      plan,
      [person.id, ...(!transfer ? agents.map(({ id }) => id) : [])],
      assignee,
    );
    if (transfer)
      plan.add(
        "kept",
        "agent assignments",
        (
          await ctx.db.query.task.findMany({
            where: inArray(
              s.task.assigneeId,
              agents.map(({ id }) => id),
            ),
          })
        ).map(taskRef),
      );
    plan.add(
      transfer ? "moved" : "kept",
      transfer ? "agent" : "disabled agent",
      agents.map(({ handle }) => handle),
      async () => {
        for (const agent of agents) {
          await ctx.audit.update("actor", agent, {
            ownerId: transfer?.id ?? null,
            disabledAt: transfer
              ? agent.disabledAt
              : (agent.disabledAt ?? stamp(ctx)),
            removedAt: transfer
              ? agent.removedAt
              : (agent.removedAt ?? stamp(ctx)),
          });
          await rerouteUnavailableHandoffs(ctx, agent.id);
        }
      },
    );
    await credentials(ctx, plan, [person.id, ...agents.map(({ id }) => id)]);
    const retainedIntegration = await accessCleanup(ctx, plan, person);
    await removeActor(ctx, plan, person, assignments, retainedIntegration);
    return plan.finish(`Removed @${person.handle}.`, {
      entity: "actor",
      id: person.id,
    });
  },
});

const agentDelete = defineOp({
  name: "agent.delete",
  mcp: "code-only",
  summary:
    "Remove an agent you own, revoke its tokens and return open tasks to the Pinnwand. Preview with dryRun.",
  kind: "destructive",
  positional: ["handle"],
  input: z.strictObject({ handle: actorRef, dryRun }),
  async handler(ctx, input) {
    human(ctx);
    const agent = found(
      await ctx.db.query.actor.findFirst({
        where: and(
          eq(s.actor.handle, input.handle),
          eq(s.actor.kind, "agent"),
          isNull(s.actor.removedAt),
        ),
      }),
      "Agent",
    );
    if (agent.ownerId !== ctx.actor.id && ctx.actor.role !== "owner")
      forbidden("Ask the agent's owner or the workspace owner to remove it.");
    await ensureIdle(ctx, [], [agent]);
    const plan = new Deletion(ctx, agent.id, input.dryRun);
    const assignments = await assignmentPlan(ctx, plan, [agent.id], null);
    await credentials(ctx, plan, [agent.id]);
    const retainedIntegration = await accessCleanup(ctx, plan, agent);
    await removeActor(ctx, plan, agent, assignments, retainedIntegration);
    return plan.finish(`Removed @${agent.handle}.`, {
      entity: "actor",
      id: agent.id,
    });
  },
});

export const removeActorOps = [personRemove, agentDelete] as const;
