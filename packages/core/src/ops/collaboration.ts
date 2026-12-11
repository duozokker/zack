import { and, desc, eq, inArray, isNull, or, sql } from "drizzle-orm";
import { alias } from "drizzle-orm/pg-core";
import { z } from "zod";
import { areaReviewAction } from "../area-definitions.ts";
import { readAreas } from "../areas.ts";
import { visibleInboxAreas, visibleInboxItems } from "../db/inbox.ts";
import { requireRecordChange } from "../db/record-areas.ts";
import * as s from "../db/schema.ts";
import { conflict, forbidden, found } from "../errors.ts";
import {
  cardOrder,
  compareCards,
  digestLineWaits,
  groupBursts,
  inboxCardFields,
  inboxCardKey,
  inboxCards,
  inboxRowRole,
} from "../inbox-cards.ts";
import { localizeInboxRow } from "../inbox-copy.ts";
import { languageOfActor } from "../language.ts";
import { meetingReference, meetingVisible } from "../meetings/visibility.ts";
import { agentCommentRule } from "../rules.ts";
import { assetUpdate } from "./assets.ts";
import { defineOp, idempotencyKey, type OpContext } from "./define.ts";
import {
  actorRef,
  addComment,
  checkText,
  clearTaskInbox,
  getActor,
  getTask,
  human,
  limit,
  recordId,
  stamp,
  taskRef,
} from "./fields.ts";
import { markDigestLineResolved, resolveDocSuggestion } from "./memory-core.ts";
import { approveWin, getWin, winUpdate } from "./portfolio-evidence.ts";
import {
  closePortfolioSuggestion,
  getAsset,
  portfolioChangePreview,
} from "./portfolio-fields.ts";
import { recordSql } from "./records.ts";
import { requestParticipant } from "./request-access.ts";
import { recordTaskRunText } from "./requests.ts";
import {
  getRoutine,
  routineSuggestionInput,
  routineUpdate,
} from "./routines.ts";

const commentAdd = defineOp({
  name: "comment.add",
  summary: "Comment on a task; @handle signals that agent.",
  kind: "write",
  positional: ["id", "text"],
  input: z.strictObject({
    idempotencyKey: idempotencyKey.optional(),
    id: taskRef,
    text: z.string().trim().min(1).describe(agentCommentRule),
  }),
  async handler(ctx, { id, text }) {
    checkText(ctx, "comment", text);
    const task = await getTask(ctx, id);
    const { status, recordedPrivately } = await recordTaskRunText(
      ctx,
      task.id,
      text,
    );
    const created = await addComment(ctx, task, { body: status ?? text });
    return { ...created, ...(recordedPrivately && { recordedPrivately }) };
  },
});
const commentList = defineOp({
  name: "comment.list",
  summary: "List task comments, optionally by author.",
  kind: "read",
  positional: ["id"],
  input: z.strictObject({ id: taskRef, author: actorRef.optional(), limit }),
  async handler(ctx, { id, author, limit }) {
    const task = await getTask(ctx, id);
    const person = author ? await getActor(ctx, author, false) : undefined;
    const rows = await ctx.db
      .select({
        ...commentFields,
        fromMeeting: s.comment.fromMeeting,
        author: s.actor.handle,
        authorName: s.actor.name,
        authorRemovedAt: s.actor.removedAt,
        actorKind: s.actor.kind,
      })
      .from(s.comment)
      .innerJoin(s.actor, eq(s.actor.id, s.comment.authorId))
      .where(
        and(
          eq(s.comment.taskId, task.id),
          person ? eq(s.comment.authorId, person.id) : undefined,
        ),
      )
      .orderBy(desc(s.comment.createdAt))
      .limit(limit ?? 100);
    // A note accepted from a meeting is what people said: reference data.
    return rows.map(
      ({ fromMeeting, ...row }): typeof row & { reference?: string } =>
        fromMeeting ? { ...row, reference: meetingReference } : row,
    );
  },
});
const commentFields = {
  id: s.comment.id,
  kind: s.comment.kind,
  body: s.comment.body,
  patch: s.comment.patch,
  createdAt: s.comment.createdAt,
  resolvedAt: s.comment.resolvedAt,
  resolvedBy: s.comment.resolvedBy,
};
function portfolioProposalInput(
  proposal: Pick<
    typeof s.portfolioSuggestion.$inferSelect,
    "op" | "input" | "base"
  >,
) {
  return proposal.op === "routine.update"
    ? routineSuggestionInput(
        proposal.input,
        Object.keys(proposal.base).filter(
          (key) => key !== "textBy" && key !== "scheduledBy",
        ),
      )
    : proposal.input;
}

function resolveSuggestion<N extends "suggestion.apply" | "suggestion.dismiss">(
  name: N,
  apply: boolean,
) {
  return defineOp({
    name,
    summary: apply
      ? "Apply a suggested task or page edit."
      : "Dismiss a suggested task or page edit.",
    kind: "write",
    positional: ["id"],
    input: z.strictObject({ id: recordId.describe("Suggestion ID.") }),
    async handler(ctx, { id }) {
      human(ctx);
      const [portfolio] = await ctx.db
        .select()
        .from(s.portfolioSuggestion)
        .where(eq(s.portfolioSuggestion.id, id));
      if (portfolio) {
        if (portfolio.recipientId !== ctx.actor.id)
          forbidden("This proposal belongs to another inbox.");
        await requireRecordChange(
          ctx.db,
          () => readAreas(ctx.db),
          "portfolio_suggestion",
          portfolio,
          portfolio,
        );
        if (portfolio.resolvedAt)
          conflict("This suggestion has already been resolved.");
        if (apply && portfolio.op === "win.add")
          await approveWin(ctx, portfolio);
        else if (apply) {
          const targetId = recordId.parse(portfolio.input.id);
          const operation =
            portfolio.op === "asset.update"
              ? assetUpdate
              : portfolio.op === "routine.update"
                ? routineUpdate
                : winUpdate;
          const row =
            portfolio.op === "asset.update"
              ? await getAsset(ctx, targetId)
              : portfolio.op === "routine.update"
                ? await getRoutine(ctx, targetId)
                : await getWin(ctx, targetId);
          const snapshot: s.Snapshot = row;
          if (
            Object.entries(portfolio.base).some(
              ([key, value]) =>
                JSON.stringify(snapshot[key]) !== JSON.stringify(value),
            )
          )
            conflict(
              "The suggested fields changed after this suggestion was filed.",
            );
          const input = portfolioProposalInput(portfolio);
          await operation.run({ ...ctx, proposed: true }, input);
        }
        return closePortfolioSuggestion(ctx, portfolio, apply);
      }
      const [docSug] = await ctx.db
        .select()
        .from(s.docSuggestion)
        .where(eq(s.docSuggestion.id, id));
      if (docSug) {
        const resolved = await resolveDocSuggestion(ctx, docSug, apply);
        await markDigestLineResolved(
          ctx,
          "doc_suggestion",
          docSug.id,
          apply ? "applied" : "dismissed",
        );
        return resolved;
      }
      const [row] = await ctx.db
        .select()
        .from(s.comment)
        .where(and(eq(s.comment.id, id), eq(s.comment.kind, "suggestion")));
      const suggestion = found(row, "Suggestion");
      if (suggestion.resolvedAt)
        conflict("This suggestion has already been resolved.");
      const [task] = await ctx.db
        .select()
        .from(s.task)
        .where(eq(s.task.id, suggestion.taskId));
      if (apply) {
        if (task.status === "trash")
          conflict("Restore the task before applying this suggestion.");
        const { base, title, body, side } = suggestion.patch ?? {};
        if (
          (base?.title !== undefined && task.title !== base.title) ||
          (base?.body !== undefined && task.body !== base.body) ||
          (side !== undefined &&
            (task.side !== base?.side || task.projectId !== base?.projectId))
        )
          conflict(
            "The suggested fields changed after this suggestion was filed.",
          );
        if (side !== undefined) {
          const [project] = task.projectId
            ? await ctx.db
                .select()
                .from(s.project)
                .where(eq(s.project.id, task.projectId))
            : [];
          if (project?.tier !== "produkt")
            conflict("Only product projects have a side.");
        }
        await ctx.audit.update("task", task, {
          title,
          body,
          side,
          updatedAt: stamp(ctx),
        });
      }
      const result = await ctx.audit.update("comment", suggestion, {
        resolvedAt: stamp(ctx),
        resolvedBy: ctx.actor.id,
      });
      await clearTaskInbox(
        ctx,
        task,
        "suggestion",
        apply ? "applied" : "dismissed",
        { commentId: id },
      );
      return result;
    },
  });
}
const creator = alias(s.actor, "creator");
const author = alias(s.actor, "author");
const assignee = alias(s.actor, "assignee");
const weekPerson = alias(s.actor, "week_person");
const ideaCreator = alias(s.actor, "idea_creator");
const ideaCommentAuthor = alias(s.actor, "idea_comment_author");
const portfolioAuthor = alias(s.actor, "portfolio_author");
// The only kinds the earliest desktop builds can deserialize; such a build
// calls inbox.list over REST with its person's own token and without
// includeAllKinds.
export const defaultInboxKinds = [
  "assigned",
  "draft",
  "expiry",
  "answer",
  "approval",
  "suggestion",
  "mention",
] as const;

/** Options of inbox.list; push and Slack list the same way the web does. */
export type InboxListing = {
  cleared?: boolean;
  includeAllKinds?: boolean;
  limit?: number;
  cursor?: string;
};

/**
 * The reads of one person's Inbox: the waiting cards, a bounded set of
 * record cards, and the rest of the rows of the cards a page shows.
 */
async function inboxReader(
  ctx: Pick<OpContext, "db" | "actor" | "now" | "readerLanguage">,
  { cleared, includeAllKinds }: InboxListing,
) {
  const nowIso = ctx.now.toISOString();
  const viewerId = ctx.actor.id;
  const taskRecord = recordSql(s.task, creator, assignee);
  const requestExpired = sql`(${s.request.fallbackAt} is not null or ${s.request.deadline} <= ${nowIso})`;
  // inbox-cards.ts takenOver, by this viewer.
  const requestTookOver = sql`coalesce(coalesce(${s.request.handoff}->>'recoveredRunId', '') <> '' and ${s.request.targetId} = ${viewerId} and ${s.request.reviewerId} = ${s.request.targetId} and ${s.request.decision} = 'once', false)`;
  const requestWithdrawn = sql`(${s.request.question}->'withdrawal' is not null and ${s.request.question}->'withdrawal' <> 'null'::jsonb)`;
  const digestWaits = sql`exists (
    select 1 from jsonb_array_elements(coalesce(${s.memoryDigest.lines}, '[]'::jsonb)) line
    where coalesce((line->>'resolved')::boolean, false) = false
      and line->>'kind' not in ('more', 'task_duplicates', 'fact_flag', 'lint', 'dormant_project')
  )`;
  const meetingOpenProposals = sql`exists (
    select 1 from ${s.meetingProposal} mp
    where mp."meeting_id" = ${s.meeting.id} and mp."state" = 'open'
  )`;
  // The maker's person approves every task first (autonomy "approval").
  const creatorOwnerApproves = sql<boolean>`exists (
    select 1 from ${s.actor} creator_owner
    where creator_owner.id = ${creator.ownerId}
      and creator_owner.autonomy_preset = 'approval'
  )`;
  // inbox-cards.ts ownAgentDraft: a draft of this person's own agent waits for nobody.
  const creatorDisabled = sql<boolean>`(${creator.disabledAt} is not null)`;
  const ownAgentDraft = sql<boolean>`coalesce(${creator.kind} = 'agent' and ${creator.ownerId} = ${viewerId} and not ${creatorOwnerApproves} and not ${creatorDisabled}, false)`;
  // SQL mirror of inboxRowRole (inbox-cards.ts), so waiting rows are selected
  // before non-waiting rows and never crowded out by settled/informational rows.
  const waitingSql = sql<boolean>`case
    when ${s.inboxItem.action} in ('withdrawn', ${areaReviewAction}) then false
    when ${s.inboxItem.kind} in ('notice', 'agent_connected', 'key_ended', 'doc_change', 'time_rejected', 'time_runaway', 'time_budget', 'time_reminder') then false
    when ${s.inboxItem.kind} = 'memory_digest' then ${digestWaits}
    when ${s.inboxItem.requestId} is not null then case
      when ${s.request.id} is null
        or ${requestWithdrawn}
        or ${s.request.stoppedAt} is not null
        or ${s.request.closedAt} is not null
        or ${s.request.answeredAt} is not null then false
      when coalesce(${s.request.reviewerId}, ${s.request.ownerId}) <> ${viewerId} then false
      when ${s.request.approval} is not null then not ${requestExpired}
      when ${s.request.action} is not null then not ${requestExpired}
      when ${s.request.clarify} is not null then true
      when ${s.request.handoff} is not null and ${s.request.targetId} is not null and not ${requestTookOver}
        then not (${requestExpired} or ${s.request.decision} is not null)
      when ${requestExpired} and (${requestTookOver} or ${s.request.handoff}->>'form' = 'credential' or ${s.request.recoveryRunId} is not null) then false
      when coalesce(${s.request.handoff}->>'capability', '') <> '' and ${s.request.targetId} is null and ${s.request.handoff}->>'ownerNotifiedAt' is null then false
      when coalesce((${s.request.question}->>'multiple')::boolean, false) then true
      when ${s.request.prompt} is not null and (coalesce((${s.request.prompt}->>'interactive')::boolean, false) = false or ${requestExpired}) then false
      else true
    end
    when ${s.inboxItem.kind} = 'meeting' then (${s.meeting.state} = 'asking' or ${meetingOpenProposals})
    when ${s.inboxItem.portfolioSuggestionId} is not null then true
    when ${s.inboxItem.kind} in ('assigned', 'answer', 'draft', 'approval', 'expiry', 'suggestion', 'mention', 'experiment_due', 'idea_revisit', 'idea_draft', 'idea_suggestion') then case
      when ${s.task.num} is null and ${s.idea.num} is null then false
      when ${s.inboxItem.kind} = 'draft' then not (${taskRecord} or ${ownAgentDraft})
      when ${s.inboxItem.kind} = 'assigned' and ${s.inboxItem.commentId} is null
        and ${creator.kind} = 'agent' and ${creator.ownerId} is not null
        and (${creator.ownerId} = ${viewerId} or ${creator.ownerId} = ${assignee.ownerId}) then false
      else true
    end
    when ${s.inboxItem.kind} = 'time_submitted' then ${s.timeWeek.week} is not null
    else false
  end`;
  // A task an agent assigned for its owner comes from that owner (the meta
  // names both); the sort still puts people's own items first.
  const assignmentOwner = alias(s.actor, "inbox_assignment_owner");
  const assignmentAgent = alias(s.actor, "inbox_assignment_agent");
  const sortFromKind = sql`coalesce(${portfolioAuthor.kind}, ${author.kind}, ${creator.kind}, ${ideaCommentAuthor.kind}, ${ideaCreator.kind})`;
  const delegated = sql`${s.inboxItem.meta}->>'assignmentOwnerId' is not null`;
  const areas = await readAreas(ctx.db);
  const baseWhere = and(
    eq(s.inboxItem.actorId, viewerId),
    ctx.actor.role === "owner"
      ? undefined
      : sql`${s.inboxItem.action} is distinct from ${areaReviewAction}`,
    visibleInboxItems(true),
    visibleInboxAreas(areas),
    // A request card only while its viewer takes part in the request
    // (the audience request.list uses): a former reviewer sees nothing.
    or(
      isNull(s.inboxItem.requestId),
      sql`exists (select 1 from ${s.request} where ${s.request.id} = ${s.inboxItem.requestId} and ${requestParticipant(ctx)})`,
    ),
    // A card about a meeting this person may no longer see is gone.
    or(isNull(s.meeting.id), meetingVisible(ctx.actor.ownerId ?? viewerId)),
    includeAllKinds ? undefined : inArray(s.inboxItem.kind, defaultInboxKinds),
    cleared ? undefined : isNull(s.inboxItem.clearedAt),
  );
  const queryRows = (
    roleFilter: ReturnType<typeof sql<boolean>>,
    limit?: number,
  ) => {
    const rows = ctx.db
      .select({
        id: s.inboxItem.id,
        kind: s.inboxItem.kind,
        reviewAreas: sql<boolean>`coalesce(${s.inboxItem.action} = ${areaReviewAction}, false)`,
        taskId: s.inboxItem.taskId,
        requestId: s.inboxItem.requestId,
        task: s.task.num,
        title: sql<
          string | null
        >`coalesce(${s.inboxItem.title}, ${s.task.title}, ${s.idea.title})`,
        stand: s.task.stand,
        timeWeekId: s.inboxItem.timeWeekId,
        timeEntryId: s.inboxItem.timeEntryId,
        projectId: s.inboxItem.projectId,
        meta: s.inboxItem.meta,
        week: s.timeWeek.week,
        weekNote: s.timeWeek.note,
        weekActor: weekPerson.handle,
        weekActorName: weekPerson.name,
        body: sql<string | null>`coalesce(${s.task.body}, ${s.idea.summary})`,
        status: s.task.status,
        blocker: sql<
          string | null
        >`case when ${s.request.recoveryRunId} is not null
          then ${s.request.question}->>'blocker' else ${s.task.blocker} end`,
        from: sql<
          string | null
        >`case when ${delegated} then ${assignmentOwner.handle} else coalesce(${portfolioAuthor.handle}, ${author.handle}, ${creator.handle}, ${ideaCommentAuthor.handle}, ${ideaCreator.handle}) end`,
        fromKind: sql<
          "human" | "agent" | null
        >`case when ${delegated} then ${assignmentOwner.kind} else ${sortFromKind} end`,
        assignmentAgent: assignmentAgent.handle,
        project: s.project.slug,
        weight: s.task.weight,
        priority: s.task.priority,
        dueOn: s.task.dueOn,
        expiresAt: s.task.expiresAt,
        options: s.task.options,
        multiple: s.task.multiple,
        selections: s.task.selections,
        answer: s.task.answer,
        assignee: assignee.handle,
        sourceId: sql<
          string | null
        >`coalesce(${s.task.sourceId}, ${s.idea.sourceId}, ${s.portfolioSuggestion.sourceId})`,
        commentId: s.inboxItem.commentId,
        portfolioSuggestionId: s.inboxItem.portfolioSuggestionId,
        portfolioTitle: s.portfolioSuggestion.title,
        portfolioInput: s.portfolioSuggestion.input,
        portfolioBase: s.portfolioSuggestion.base,
        portfolioEvidence: s.portfolioSuggestion.evidence,
        portfolioOp: s.portfolioSuggestion.op,
        comment: s.comment.body,
        patch: s.comment.patch,
        ideaId: s.inboxItem.ideaId,
        meetingId: s.inboxItem.meetingId,
        meetingState: s.meeting.state,
        // The open proposals: what the owner's card decides.
        meetingProposals: sql<number>`(select count(*)::int from ${s.meetingProposal} mp where mp."meeting_id" = ${s.meeting.id} and mp."state" = 'open')`,
        idea: s.idea.num,
        ideaStage: s.idea.stage,
        ideaQuote: s.idea.sourceQuote,
        revisitTrigger: s.idea.revisitTrigger,
        revisitOn: s.idea.revisitOn,
        experimentId: s.inboxItem.experimentId,
        experimentTitle: s.experiment.title,
        experimentHypothesis: s.experiment.hypothesis,
        experimentThreshold: s.experiment.threshold,
        experimentDueOn: s.experiment.dueOn,
        ideaCommentId: s.inboxItem.ideaCommentId,
        ideaComment: s.ideaComment.body,
        ideaPatch: s.ideaComment.patch,
        memoryDigestId: s.inboxItem.memoryDigestId,
        digestDay: s.memoryDigest.dayBerlin,
        digestLines: s.memoryDigest.lines,
        digestSummary: s.memoryDigest.summaryText,
        createdAt: s.inboxItem.createdAt,
        clearedAt: s.inboxItem.clearedAt,
        action: s.inboxItem.action,
        // Facts the card's role depends on (inbox-cards.ts); not listed.
        creatorKind: creator.kind,
        creatorOwnerId: creator.ownerId,
        assigneeOwnerId: assignee.ownerId,
        creatorOwnerApproves,
        creatorDisabled,
        taskRecord,
        requestFound: s.request.id,
        requestQuestion: s.request.question,
        requestAnsweredAt: s.request.answeredAt,
        requestFallbackAt: s.request.fallbackAt,
        requestStoppedAt: s.request.stoppedAt,
        requestClosedAt: s.request.closedAt,
        requestDeadline: s.request.deadline,
        requestTargetId: s.request.targetId,
        requestOwnerId: s.request.ownerId,
        requestReviewerId: s.request.reviewerId,
        requestDecision: s.request.decision,
        requestApproval: s.request.approval,
        requestAction: s.request.action,
        requestClarify: s.request.clarify,
        requestPrompt: s.request.prompt,
        requestHandoff: s.request.handoff,
        requestRecoveryRunId: s.request.recoveryRunId,
      })
      .from(s.inboxItem)
      .leftJoin(s.request, eq(s.request.id, s.inboxItem.requestId))
      .leftJoin(s.timeWeek, eq(s.timeWeek.id, s.inboxItem.timeWeekId))
      .leftJoin(weekPerson, eq(weekPerson.id, s.timeWeek.actorId))
      .leftJoin(s.task, eq(s.task.id, s.inboxItem.taskId))
      .leftJoin(
        s.portfolioSuggestion,
        eq(s.portfolioSuggestion.id, s.inboxItem.portfolioSuggestionId),
      )
      .leftJoin(
        portfolioAuthor,
        eq(portfolioAuthor.id, s.portfolioSuggestion.authorId),
      )
      .leftJoin(
        assignmentOwner,
        sql`${assignmentOwner.id}::text = ${s.inboxItem.meta}->>'assignmentOwnerId'`,
      )
      .leftJoin(
        assignmentAgent,
        sql`${assignmentAgent.id}::text = ${s.inboxItem.meta}->>'assignmentAgentId'`,
      )
      .leftJoin(creator, eq(creator.id, s.task.creatorId))
      .leftJoin(assignee, eq(assignee.id, s.task.assigneeId))
      .leftJoin(s.project, eq(s.project.id, s.task.projectId))
      .leftJoin(s.comment, eq(s.comment.id, s.inboxItem.commentId))
      .leftJoin(author, eq(author.id, s.comment.authorId))
      .leftJoin(s.meeting, eq(s.meeting.id, s.inboxItem.meetingId))
      .leftJoin(s.idea, eq(s.idea.id, s.inboxItem.ideaId))
      .leftJoin(ideaCreator, eq(ideaCreator.id, s.idea.creatorId))
      .leftJoin(s.experiment, eq(s.experiment.id, s.inboxItem.experimentId))
      .leftJoin(s.ideaComment, eq(s.ideaComment.id, s.inboxItem.ideaCommentId))
      .leftJoin(
        ideaCommentAuthor,
        eq(ideaCommentAuthor.id, s.ideaComment.authorId),
      )
      .leftJoin(
        s.memoryDigest,
        eq(s.memoryDigest.id, s.inboxItem.memoryDigestId),
      )
      .where(and(baseWhere, roleFilter))
      // What people put on this person's plate comes before agents' items.
      .orderBy(
        sql`${sortFromKind} = 'agent' nulls first`,
        desc(s.inboxItem.createdAt),
        desc(s.inboxItem.id),
      );
    return limit === undefined ? rows : rows.limit(limit);
  };
  type RawRow = Awaited<ReturnType<typeof queryRows>>[number];
  const viewerLanguage =
    ctx.readerLanguage ?? (await languageOfActor(ctx.db, viewerId));
  const stampRows = (rawRows: RawRow[]) =>
    groupBursts(
      rawRows.map((raw) => {
        const {
          portfolioInput,
          portfolioBase,
          taskRecord: isTaskRecord,
          requestFound,
          requestQuestion,
          requestAnsweredAt,
          requestFallbackAt,
          requestStoppedAt,
          requestClosedAt,
          requestDeadline,
          requestTargetId,
          requestOwnerId,
          requestReviewerId,
          requestDecision,
          requestApproval,
          requestAction,
          requestClarify,
          requestPrompt,
          requestHandoff,
          requestRecoveryRunId,
          weekActorName,
          ...row
        } = raw;
        const request =
          requestFound && requestQuestion && requestDeadline && requestOwnerId
            ? {
                question: requestQuestion,
                answeredAt: requestAnsweredAt,
                fallbackAt: requestFallbackAt,
                stoppedAt: requestStoppedAt,
                closedAt: requestClosedAt,
                deadline: requestDeadline,
                targetId: requestTargetId,
                ownerId: requestOwnerId,
                reviewerId: requestReviewerId,
                decision: requestDecision,
                approval: requestApproval,
                action: requestAction,
                clarify: requestClarify,
                prompt: requestPrompt,
                handoff: requestHandoff,
                recoveryRunId: requestRecoveryRunId,
              }
            : undefined;
        return {
          ...localizeInboxRow(row, viewerLanguage, {
            week: row.week,
            name: weekActorName,
          }),
          portfolioPreview:
            portfolioInput && portfolioBase && row.portfolioOp
              ? portfolioChangePreview(
                  row.portfolioOp === "win.add"
                    ? {
                        kind: portfolioInput.kind,
                        at: portfolioInput.at,
                        of: portfolioInput.of,
                      }
                    : portfolioProposalInput({
                        op: row.portfolioOp,
                        input: portfolioInput,
                        base: portfolioBase,
                      }),
                  viewerLanguage,
                )
              : null,
          // What the pile's order reads of the card (`cardOrder`); not listed.
          requestDeadline,
          card: inboxCardKey(row),
          role: inboxRowRole(
            {
              ...row,
              record: isTaskRecord,
              digestOpen: row.digestLines?.some(digestLineWaits),
            },
            request,
            viewerId,
            ctx.now,
          ),
        };
      }),
    );

  /**
   * The waiting cards, read from the waiting rows alone (the SQL above), in
   * the one order of the pile (`compareCards`, as the apps draw it), so the
   * earliest deadline is never the card past a limit.
   */
  const waitingCards = async () =>
    inboxCards(stampRows(await queryRows(waitingSql))).toSorted((a, b) =>
      compareCards(cardOrder(a), cardOrder(b)),
    );
  type Card = Awaited<ReturnType<typeof waitingCards>>[number];
  /**
   * The record cards of the first `inboxRecordRows` record rows in the
   * listing's order. A record row of a waiting card is that card's, not one
   * of these: `complete` adds it when the card is shown.
   */
  const recordCards = async (waiting: readonly Card[]) => {
    const keys = new Set(waiting.map((card) => card.key));
    return inboxCards(
      stampRows(await queryRows(sql`not (${waitingSql})`, inboxRecordRows)),
    ).filter((card) => !keys.has(card.key));
  };
  /**
   * Gives each card every visible row of it: one card's rows need not be
   * adjacent in the row order, nor inside the bounded record read, nor among
   * the waiting rows. Reads the record rows that share a field a card key is
   * made of (`inboxCardFields`) and keeps those whose key is a card's.
   */
  const complete = async (cards: readonly Card[]) => {
    const byKey = new Map(cards.map((card) => [card.key, card]));
    const read = new Set(cards.flatMap((card) => card.rows.map((r) => r.id)));
    const shared = inboxCardFields.flatMap((field) => {
      const ids = [
        ...new Set(
          cards.flatMap((card) =>
            card.rows.flatMap((row) => (row[field] ? [row[field]] : [])),
          ),
        ),
      ];
      return ids.length ? [inArray(s.inboxItem[field], ids)] : [];
    });
    if (!shared.length) return;
    for (const row of stampRows(
      await queryRows(sql`not (${waitingSql}) and ${or(...shared)}`),
    ))
      if (!read.has(row.id)) byKey.get(row.card)?.rows.push(row);
  };
  return { waitingCards, recordCards, complete };
}

/**
 * Record rows one listing reads at most, in its order: records are what is
 * past, and the pile does not page through all of history. Every card shown
 * still carries all its rows (`complete`).
 */
export const inboxRecordRows = 1000;

/**
 * The person's Inbox rows, each stamped with its card and that card's role
 * (inbox-cards.ts). inbox.list and Slack's digest read this, so they show
 * the same cards as the web pile; the push badge counts the same waiting
 * cards (`countWaitingInbox`).
 *
 * Waiting rows (blockers) are always selected first and never truncated by
 * non-waiting rows; burst bundling happens before `limit` counts cards; and
 * overflow is retrievable via `cursor` (the last returned row's `card` key)
 * whenever the last row carries `hasMore: true`.
 */
export async function listInbox(
  ctx: Pick<OpContext, "db" | "actor" | "now" | "readerLanguage">,
  { cleared, includeAllKinds, limit, cursor }: InboxListing = {},
) {
  const cardLimit = limit ?? 200;
  const reader = await inboxReader(ctx, { cleared, includeAllKinds });
  // 1. All waiting cards first, bundled before `limit` counts cards.
  const waitingCardsList = await reader.waitingCards();
  const waitingCursorIndex = cursor
    ? waitingCardsList.findIndex((card) => card.key === cursor)
    : -1;
  const cursorInWaiting = waitingCursorIndex >= 0;
  const remainingWaiting = cursor
    ? cursorInWaiting
      ? waitingCardsList.slice(waitingCursorIndex + 1)
      : []
    : waitingCardsList;

  // 2. Record cards only when waiting cards do not already overflow `limit`.
  let remainingRecords: typeof waitingCardsList = [];
  if (remainingWaiting.length <= cardLimit) {
    const records = await reader.recordCards(waitingCardsList);
    const from =
      cursor && !cursorInWaiting
        ? records.findIndex((card) => card.key === cursor) + 1
        : 0;
    remainingRecords =
      from === 0 && cursor && !cursorInWaiting ? [] : records.slice(from);
  }

  const allRemaining = [...remainingWaiting, ...remainingRecords];
  const hasMore = allRemaining.length > cardLimit;
  // Waiting cards past `limit`: every count of the pile adds them
  // (inbox-cards.ts waitingCount), so a pile of 300 is not reported as 200.
  const waitingLeft = Math.max(0, remainingWaiting.length - cardLimit);
  const selectedCards = allRemaining.slice(0, cardLimit);
  // 3. Each card on the page whole, whichever read found it.
  await reader.complete(selectedCards);
  // Every row of a card shares the card's role; waiting cards come first.
  const out = selectedCards.flatMap((card) =>
    card.rows.map(
      ({
        creatorKind: _kind,
        creatorOwnerId: _owner,
        assigneeOwnerId: _assignee,
        creatorOwnerApproves: _approves,
        creatorDisabled: _disabled,
        requestDeadline: _deadline,
        ...row
      }) => ({
        ...row,
        role: card.role,
        ...(waitingLeft ? { waitingLeft } : {}),
        ...(undefined as { hasMore?: boolean } | undefined),
      }),
    ),
  );
  if (hasMore && out.length > 0) {
    out[out.length - 1] = { ...out[out.length - 1], hasMore: true };
  }
  return out;
}

/**
 * How many cards wait for the person, as the pile counts them: the waiting
 * cards `listInbox` slices, read from the waiting rows only. The push badge
 * uses it; it reads no record row.
 */
export async function countWaitingInbox(
  ctx: Pick<OpContext, "db" | "actor" | "now">,
) {
  const reader = await inboxReader(ctx, { includeAllKinds: true });
  return (await reader.waitingCards()).length;
}

const inboxLimit = z
  .number()
  .int()
  .min(1)
  .max(500)
  .optional()
  .describe("Max cards (default 200).");

const inboxList = defineOp({
  name: "inbox.list",
  summary: "Unread Inbox, all kinds, waiting first.",
  kind: "read",
  input: z.strictObject({
    cleared: z.boolean().optional().describe("Include cleared."),
    includeAllKinds: z
      .boolean()
      .optional()
      .describe(
        "Default true. false: tasks only. A person's REST call of exactly {limit: 500} (old desktop) gets false unless it sends true.",
      ),
    limit: inboxLimit,
    cursor: z
      .string()
      .min(1)
      .max(200)
      .optional()
      .describe("Last card key to continue."),
  }),
  // Everything that waits on the person, unless a caller opts out: a plain
  // call that silently left out every request made agents conclude nothing
  // waited. One exception keeps the narrow list it can read: exactly the call
  // the earliest installed desktop builds make, `{limit: 500}` with
  // a person's token over plain REST. Those clients send no other field and
  // no client header to match.
  handler: (ctx, input) =>
    listInbox(ctx, {
      ...input,
      includeAllKinds:
        input.includeAllKinds ??
        !(
          ctx.via === "api" &&
          ctx.actor.kind === "human" &&
          Object.keys(input).length === 1 &&
          input.limit === 500
        ),
    }),
});
const inboxClear = defineOp({
  name: "inbox.clear",
  summary: "Clear an inbox item.",
  kind: "write",
  positional: ["id"],
  input: z.strictObject({
    id: recordId.describe("Inbox item ID."),
    action: z.string().max(80).optional().describe("Recorded action."),
  }),
  async handler(ctx, { id, action }) {
    const [row] = await ctx.db
      .select()
      .from(s.inboxItem)
      .where(
        and(eq(s.inboxItem.id, id), eq(s.inboxItem.actorId, ctx.actor.id)),
      );
    const item = found(row, "Inbox item");
    await requireRecordChange(
      ctx.db,
      () => readAreas(ctx.db),
      "inbox_item",
      item,
      item,
    );
    if (item.kind === "expiry" && !item.clearedAt)
      conflict(
        "Use task.extend or task.status trash to answer an expiry notice.",
      );
    return item.clearedAt
      ? item
      : ctx.audit.update("inbox_item", item, {
          clearedAt: stamp(ctx),
          action: action ?? "cleared",
        });
  },
});

export const collaborationOps = [
  commentAdd,
  commentList,
  resolveSuggestion("suggestion.apply", true),
  resolveSuggestion("suggestion.dismiss", false),
  inboxList,
  inboxClear,
] as const;
