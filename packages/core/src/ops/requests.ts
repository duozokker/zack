import { randomUUID } from "node:crypto";
import { t } from "@zack/i18n";
import {
  and,
  asc,
  desc,
  eq,
  exists,
  gt,
  inArray,
  isNotNull,
  isNull,
  lte,
  ne,
  notExists,
  or,
  type SQLWrapper,
  sql,
} from "drizzle-orm";
import { alias } from "drizzle-orm/pg-core";
import { z } from "zod";
import {
  queueSignal,
  unreadRequestFollowUps,
  wakeTaskSession,
} from "../agent-signals.ts";
import { areaDisabled, isAreaOn, readAreas } from "../areas.ts";
import { writeTransaction } from "../db/index.ts";
import {
  requestArea,
  requireRecordChange,
  visibleRequest,
} from "../db/record-areas.ts";
import {
  actor,
  agentRun,
  event,
  type HandoffTurn,
  inboxItem,
  keyBundle,
  request,
  type StandNotes,
  task,
} from "../db/schema.ts";
import {
  conflict,
  forbidden,
  found,
  maxLengthMessage,
  validation,
} from "../errors.ts";
import { Audit } from "../events.ts";
import { requestRole, takenOver } from "../inbox-cards.ts";
import {
  formatRequestWithdrawn,
  type RequestCopy,
  renderRequestCopy,
  renderSshApproval,
  requestOptionLabel,
} from "../inbox-copy.ts";
import { languageOfActor, resolvedWorkspaceLanguage } from "../language.ts";
import { configuredPush, sendPush } from "../push.ts";
import { runHandoffId, sessionRun } from "../run-fields.ts";
import { fieldLimits } from "../text-limits.ts";
import { resolveInstallation, splitAddress } from "./agent-machines.ts";
import { approvalPayload, freezeApproval } from "./approval-action.ts";
import type { OpContext, RunContext } from "./define.ts";
import { defineOp, idempotencyKey } from "./define.ts";
import {
  actorRef,
  datetime,
  getActor,
  getTask,
  options,
  recordId,
  selectedOptions,
  selectionList,
  slug,
  taskRef,
  workspaceUrl,
} from "./fields.ts";
import { authorizedRelease, grantExpiry } from "./handoff-consent.ts";
import {
  deliverWorkTask,
  handoffRunRequest,
  workRequestFor,
} from "./handoff-work.ts";
import { personOf } from "./key-bundles.ts";
import { relatedKeyActivity } from "./key-related.ts";
import { redactKeyReview } from "./key-review-privacy.ts";
import {
  applyKeyReview,
  endOwnKeyBatch,
  type KeyOutcome,
  keyBatchOf,
  keyRequesterStatus,
  keyReviewOutcome,
  withdrawKeyBatch,
} from "./key-reviews.ts";
import {
  activeActor,
  activeRecipient,
  mayLearn,
  routable,
  storedKeyRef,
} from "./recipients.ts";
import { samePerson } from "./records.ts";
import {
  assertRequestTaskAvailable,
  assertRequestTaskVisible,
  canSeeRequestTask,
  handoffRole,
  isRequestReceiver,
  keyBatchRef,
  keyReviewBatch,
  publicHandoff,
  releasedRequestDecisions,
  requestParticipant,
  requestTaskAvailable,
  requestTaskVisibility,
} from "./request-access.ts";
import {
  autonomyPreset,
  effectiveActionMode,
  ownerPreset,
  setActionPolicy,
} from "./request-policy.ts";
import {
  assertPrivateCredentialInput,
  credentialValue,
  revokeSecret,
  sealCredential,
} from "./request-secrets.ts";
import { requestSlot } from "./request-slots.ts";
import { cardNext, requestLine as line, requestText } from "./request-text.ts";
import { outcomeCursor, waitForAgentEvents, waitForUpdate } from "./wait.ts";

type Request = typeof request.$inferSelect;

const questionFields = {
  activity: line(300, "What you’re doing."),
  blocker: line(300, "What stops you."),
  question: line(300, "One question in the recipient’s language."),
  options,
  recommended: line(120, "The option you recommend, copied exactly."),
  reason: line(300, "Why you recommend it."),
  fallback: line(300, "What you’ll do if nobody answers."),
};

const unanswered = and(isNull(request.answeredAt), isNull(request.stoppedAt));

/** Agent replies in a row on one hand-over without a person; then the owner decides. */
export const threadTurnCap = 16;
/**
 * One agent's replies to other agents in 24 hours, across all threads:
 * six full threads, more than a person reads in a day. A loop between two
 * agents that answer each other every minute stops within two hours
 * instead of running overnight.
 */
export const dailyTurnCap = 100;

/** An agent's answer to another agent: several lines, code allowed. */
const handoffAnswer = (description?: string) => {
  const shape = z
    .string()
    .trim()
    .min(1)
    .max(fieldLimits.handoffAnswer, {
      error: ({ input }) =>
        `${maxLengthMessage(fieldLimits.handoffAnswer, String(input).length)}.`,
    });
  return description ? shape.describe(description) : shape;
};

function state(row: Request, now: Date) {
  if (row.question.withdrawal) return "withdrawn";
  if (row.answeredAt) return "answered";
  if (row.fallbackAt || Date.parse(row.deadline) <= +now) return "fallback";
  return "pending";
}

function requestStatus(
  row: Request,
  now: Date,
):
  | "submitted"
  | "working"
  | "input_required"
  | "completed"
  | "rejected"
  | "canceled"
  | "failed" {
  if (row.handoff?.returnedAt && !row.targetId) return "rejected";
  if (row.stoppedAt || row.closedAt) return "canceled";
  if (row.decision === "denied" || row.verdict === "no") return "rejected";
  if (row.answeredAt) return "completed";
  if (state(row, now) === "fallback") return "failed";
  if (
    !row.handoff ||
    (row.reviewerId && !row.decision) ||
    (!row.targetId && row.handoff.ownerNotifiedAt)
  )
    return "input_required";
  return row.decision ? "working" : "submitted";
}

/** A delivery's receipt on its task. A question's answer stays on the request. */
/**
 * The one comment a hand-over leaves on its task, a team-visible record:
 * what happened and the request id, never the result, evidence or a reason.
 * Those stay in the request, behind requestParticipant.
 */
async function taskReceipt(
  ctx: RunContext,
  row: Request,
  kind: "done" | "secret" | "returned" | "withdrawn",
  taskId: string | null = row.taskId,
) {
  if (!taskId || row.handoff?.form === "question") return;
  const language = await resolvedWorkspaceLanguage(ctx.db);
  const id = row.id;
  const body =
    kind === "secret"
      ? t(language, "serverInbox.handoffSecretDone", { id })
      : kind === "returned"
        ? t(language, "serverInbox.handoffReturnedReceipt", { id })
        : kind === "withdrawn"
          ? t(language, "serverInbox.handoffWithdrawn", {
              by: ctx.actor.handle,
              id,
            })
          : t(language, "serverInbox.handoffDone", { id });
  await ctx.audit.insert("comment", {
    taskId,
    authorId: ctx.actor.id,
    kind: "answer",
    body,
  });
}

/**
 * A request as its requester reads it. `url` opens exactly this card in the
 * person's Inbox (web; the desktop app follows the same link), also once it
 * is answered, expired or withdrawn: the one link to hand a person. A key
 * review's values show only to its owner (`viewer`).
 */
const presentation = (
  row: Request,
  now: Date,
  origin?: string,
  viewer?: string,
) => {
  const rendered = renderRequestCopy(row, "en");
  if (row.recoveryRunId) {
    const option = (value: string) =>
      requestOptionLabel(row.recoveryRunId, value, "en");
    rendered.question.options = row.question.options.map(option);
    rendered.question.recommended = option(row.question.recommended);
  }
  return {
    ...rendered,
    url: workspaceUrl({ origin }, `/inbox?r=${row.id}`),
    handoff: publicHandoff(rendered.handoff),
    approval:
      row.ownerId === viewer ? row.approval : redactKeyReview(row.approval),
    credentialRef:
      row.secretRef && !row.stoppedAt ? `secret://${row.secretRef}` : null,
    status: requestStatus(row, now),
    state: state(row, now),
  };
};

function questionWithCopy(row: Request, copy: RequestCopy) {
  const question = renderRequestCopy(row, "en").question;
  return { ...question, generatedCopy: { ...question.generatedCopy, ...copy } };
}

/** The person's card for a request: the link to pass on as it is. */
export const requestCardUrl = (ctx: Pick<OpContext, "origin">, id: string) =>
  workspaceUrl(ctx, `/inbox?r=${id}`);

/**
 * What an agent gets back when it asks a person: the request, its card's
 * link and what to do with it. The person answers on the card; the agent
 * waits and never answers its own request in their browser.
 */
function asked(ctx: OpContext, row: Request) {
  const shown = presentation(row, ctx.now, ctx.origin);
  return { ...shown, next: cardNext([shown.url], row.id) };
}

/**
 * Who answered each request, when and through which door (`ui` is the web
 * app, `slack`, `api`, `cli`, `mcp`): read from the answer's history event,
 * so the request needs no column of its own.
 */
/** The door an answer came through: the audit `via`, or the desktop app. */
type AnsweredVia = (typeof event.$inferSelect)["via"] | "desktop";

async function answerOrigins(ctx: OpContext, rows: Request[]) {
  const answered = rows.filter((row) => row.answeredAt);
  const origins = new Map<
    string,
    {
      by: string | null;
      via: AnsweredVia;
      keys: KeyOutcome | null;
    }
  >();
  if (!answered.length) return origins;
  const events = await ctx.db
    .select({
      at: event.at,
      actorId: event.actorId,
      via: event.via,
      changes: event.changes,
      by: actor.handle,
    })
    .from(event)
    .leftJoin(actor, eq(actor.id, event.actorId))
    .where(
      inArray(event.at, [
        ...new Set(answered.map((row) => row.answeredAt as string)),
      ]),
    );
  for (const row of answered)
    for (const entry of events) {
      // The change that set `answeredAt`, whichever op it was: an answer, a denial.
      const change = entry.changes.find(
        (item) =>
          item.entity === "request" &&
          item.id === row.id &&
          !item.before?.answeredAt &&
          item.after?.answeredAt === row.answeredAt,
      );
      // Older answers from the desktop app carry no mark and read as "api".
      if (change)
        origins.set(row.id, {
          by: entry.by,
          via: change.app ? "desktop" : entry.via,
          // A key card's outcome is what the answer did to its leases. An
          // extension over several collections flushes each earlier lease as
          // its own event of the same answer: same moment, same actor.
          keys: row.approval?.review
            ? await keyReviewOutcome(
                ctx.db,
                events
                  .filter(
                    (other) =>
                      other.at === entry.at && other.actorId === entry.actorId,
                  )
                  .flatMap((other) => other.changes),
                row.id,
              )
            : null,
        });
    }
  return origins;
}

async function requestById(ctx: OpContext, id: string, actionable = false) {
  const [row] = await ctx.db
    .select()
    .from(request)
    .where(and(eq(request.id, id), requestTaskVisibility(ctx, request.taskId)));
  const result = found(row, "Request");
  const area = requestArea(result);
  if (area && !(await isAreaOn(ctx.db, area))) throw areaDisabled(area);
  if (actionable) {
    if (result.question.withdrawal)
      conflict("This request was withdrawn. Create a new request if needed.");
    if (result.stoppedAt) conflict("This handoff was stopped.");
    if (result.closedAt)
      conflict("This request was closed when its task was trashed.");
    await assertRequestTaskAvailable(ctx, result.taskId);
  }
  return result;
}

async function insertRequest(
  ctx: RunContext,
  input: typeof request.$inferInsert,
) {
  await assertRequestTaskAvailable(ctx, input.taskId ?? null);
  const run = input.taskId ? await sessionRun(ctx, input.taskId) : undefined;
  return ctx.audit.insert("request", { ...input, runId: run?.id ?? null });
}

export async function notifyOwner(
  ctx: RunContext,
  row: Request,
  rerouted = false,
) {
  const recipientId = row.reviewerId ?? row.ownerId;
  const [recipient] = await ctx.db
    .select()
    .from(actor)
    .where(eq(actor.id, recipientId));
  if (!recipient || recipient.disabledAt) {
    if (row.question.withdrawal) return;
    forbidden("This request has no active human recipient.");
  }
  await assertRequestTaskVisible({ ...ctx, actor: recipient }, row.taskId);
  const [existing] = rerouted
    ? await ctx.db
        .select()
        .from(inboxItem)
        .where(eq(inboxItem.requestId, row.id))
    : [];
  const withdrawn = row.question.withdrawal;
  const recipientLanguage = withdrawn
    ? await languageOfActor(ctx.db, recipientId)
    : undefined;
  const notice = withdrawn
    ? {
        action: "withdrawn",
        title: formatRequestWithdrawn(
          {
            question: row.question.question,
            by: withdrawn.by,
            reason: withdrawn.reason,
          },
          recipientLanguage ?? "en",
        ),
        meta: {
          withdrawn: {
            question: row.question.question,
            by: withdrawn.by,
            reason: withdrawn.reason,
          },
        },
      }
    : undefined;
  const delivery = existing
    ? await ctx.audit.update("inbox_item", existing, {
        actorId: recipientId,
        clearedAt: null,
        action: `request-rerouted:${randomUUID()}`,
        ...notice,
        createdAt: ctx.now.toISOString(),
      })
    : await ctx.audit.insert("inbox_item", {
        kind: "request",
        actorId: recipientId,
        taskId: row.taskId,
        requestId: row.id,
        title: row.question.question,
        ...notice,
      });
  if (withdrawn) return;
  const push = ctx.push ?? configuredPush;
  if (push)
    ctx.afterCommit.push(async (db) => {
      const area = requestArea(row);
      if (area && !(await isAreaOn(db, area))) return;
      const current = await db.query.inboxItem.findFirst({
        where: and(eq(inboxItem.id, delivery.id), isNull(inboxItem.clearedAt)),
      });
      // Only what waits for the person pushes, as the badge counts it: a
      // terminal-only harness prompt is noted, not pushed.
      if (
        !current ||
        current.actorId !== recipientId ||
        current.action !== delivery.action ||
        requestRole(row, recipientId, ctx.now) !== "blocker"
      )
        return;
      await sendPush(db, push, recipientId, (language) => ({
        title: t(
          language,
          row.approval
            ? "serverPush.requestApprovalTitle"
            : row.action
              ? "serverPush.requestActionTitle"
              : row.clarify
                ? "serverPush.requestClarifyTitle"
                : row.handoff
                  ? "serverPush.requestHandoffTitle"
                  : row.prompt
                    ? "serverPush.requestPromptTitle"
                    : "serverPush.requestQuestionTitle",
        ),
        body: renderSshApproval(renderRequestCopy(row, language), language)
          .question.question,
        path: `/inbox?r=${row.id}`,
        tag: delivery.action
          ? `zack-request-${row.id}-${delivery.action}`
          : `zack-request-${row.id}`,
      }));
    });
}

export async function offerRecovery(
  ctx: RunContext,
  linked: typeof task.$inferSelect,
  run: typeof agentRun.$inferSelect,
  handoff?: { requestId: string; status: string },
) {
  const agent = await ctx.db.query.actor.findFirst({
    where: eq(actor.id, run.agentId),
  });
  if (!agent?.ownerId) return;
  const owner = await ctx.db.query.actor.findFirst({
    where: and(eq(actor.id, agent.ownerId), isNull(actor.disabledAt)),
  });
  if (!owner || !(await canSeeRequestTask({ ...ctx, actor: owner }, linked.id)))
    return;
  const original =
    handoff &&
    (await ctx.db.query.request.findFirst({
      where: eq(request.id, handoff.requestId),
    }));
  const blocker = handoff?.status ?? linked.blocker;
  const agents = await ctx.db
    .select({ handle: actor.handle })
    .from(actor)
    .where(
      and(
        eq(actor.kind, "agent"),
        eq(actor.ownerId, owner.id),
        original?.handoff?.capability
          ? sql`${actor.capabilityProfile}->'tags' ? ${original.handoff.capability}`
          : undefined,
        routable(ctx),
      ),
    )
    .orderBy(actor.handle)
    .limit(3);
  const takeOverSelf = t("en", "serverInbox.recoveryTakeOverSelf");
  const card = await ctx.audit.insert("request", {
    taskId: linked.id,
    ownerId: owner.id,
    requesterId: run.agentId,
    recoveryRunId: run.id,
    deadline: new Date(+ctx.now + 7 * 86400000).toISOString(),
    question: {
      generatedCopy: {
        blocker: blocker == null ? "recoveryBlocker" : undefined,
        fallback: "recoveryFallback",
      },
      question: t("en", "serverInbox.recoveryQuestion"),
      activity: linked.title,
      blocker: blocker ?? t("en", "serverInbox.recoveryBlocker"),
      options: [...agents.map((item) => `@${item.handle}`), takeOverSelf],
      recommended: takeOverSelf,
      reason: "",
      fallback: t("en", "serverInbox.recoveryFallback"),
    },
  });
  await notifyOwner(ctx, card);
}

async function applyRecovery(
  ctx: RunContext,
  row: Request,
  reply: string | undefined,
) {
  if (
    !reply ||
    !row.question.options.some(
      (option) =>
        requestOptionLabel(row.recoveryRunId, option, "en") ===
        requestOptionLabel(row.recoveryRunId, reply, "en"),
    ) ||
    !row.taskId
  )
    validation("Choose a listed recipient after checking the previous run.");
  const linked = found(
    await ctx.db.query.task.findFirst({ where: eq(task.id, row.taskId) }),
    "Task",
  );
  if (
    linked.uncertainRunId !== row.recoveryRunId ||
    linked.previousRun?.id !== row.recoveryRunId ||
    linked.assigneeId !== row.requesterId ||
    linked.projectId !== linked.previousRun?.projectId ||
    linked.status !== "todo"
  )
    conflict("This recovery card is stale. Review the current task.");
  const assignee = reply.startsWith("@") ? reply.slice(1) : ctx.actor.handle;
  const active =
    assignee === ctx.actor.handle
      ? ctx.actor
      : (
          await ctx.db
            .select()
            .from(actor)
            .where(
              and(
                eq(actor.handle, assignee),
                eq(actor.ownerId, ctx.actor.id),
                routable(ctx),
              ),
            )
            .limit(1)
        )[0];
  if (!active)
    conflict("The selected agent is offline. Choose another recipient.");
  const original = await ctx.db.query.request.findFirst({
    where: workRequestFor(linked.id),
  });
  if (original?.handoff) {
    if (
      original.targetId !== row.requesterId ||
      original.stoppedAt ||
      original.closedAt ||
      state(original, ctx.now) !== "pending" ||
      !original.decision ||
      original.decision === "denied" ||
      active.id === original.requesterId ||
      (active.kind === "agent" &&
        original.handoff.capability &&
        !active.capabilityProfile?.tags.includes(
          original.handoff.capability,
        )) ||
      !(await canSeeRequestTask({ ...ctx, actor: active }, original.taskId))
    )
      conflict(
        "The replacement needs access and the exact capability for this open handoff.",
      );
    const transferred = await ctx.audit.update("request", original, {
      targetId: active.id,
      reviewerId: ctx.actor.id,
      decision: "once",
      decidedAt: ctx.now.toISOString(),
      handoff: {
        ...original.handoff,
        recoveredRunId: row.recoveryRunId ?? undefined,
      },
    });
    if (active.kind === "human") await notifyOwner(ctx, transferred, true);
  }
  await ctx.audit.update("task", linked, {
    uncertainRunId: null,
    blocker: linked.blocker === linked.previousRun?.summary ? null : undefined,
  });
  const { assignTask } = await import("./tasks.ts");
  await assignTask.handler(ctx, { id: linked.num, assignee });
}

async function requestOwner(ctx: OpContext) {
  if (ctx.actor.kind !== "agent" || !ctx.actor.ownerId)
    forbidden("Sign in as an agent with a human owner.");
  const [owner] = await ctx.db
    .select()
    .from(actor)
    .where(
      and(
        eq(actor.id, ctx.actor.ownerId),
        eq(actor.kind, "human"),
        isNull(actor.disabledAt),
      ),
    );
  if (!owner) forbidden("This agent needs an active human owner.");
  return owner;
}

export async function limitRequests(ctx: OpContext) {
  const recent = await ctx.db
    .select({ createdAt: request.createdAt })
    .from(request)
    .where(
      and(
        eq(request.requesterId, ctx.actor.id),
        sql`coalesce(${request.approval}->'review'->>'stage','') <> 'owner'`,
        gt(request.createdAt, new Date(+ctx.now - 3_600_000).toISOString()),
      ),
    )
    .orderBy(desc(request.createdAt))
    .limit(6);
  if (recent.length >= 6)
    conflict(
      `Limit: 6 requests per hour. The next one is possible at ${new Date(Date.parse(recent[5].createdAt) + 3_600_000).toISOString()}. Bundle related questions with request.clarify, or decide reversible details yourself.`,
    );
}

const ask = defineOp({
  name: "request.ask",
  kind: "write",
  summary: "Ask one Inbox question in the recipient’s language.",
  input: z.strictObject({
    idempotencyKey: idempotencyKey.optional(),
    ...questionFields,
    to: actorRef.optional(),
    multiple: z.boolean().optional().describe("Allow several listed answers."),
    deadline: datetime,
    riskyFallback: z
      .boolean()
      .optional()
      .describe("One reminder for a risky fallback."),
    task: taskRef.optional(),
  }),
  async handler(ctx, { deadline, task, riskyFallback, to, ...question }) {
    const owner = await requestOwner(ctx);
    const recipient = to ? await getActor(ctx, to) : owner;
    if (recipient.kind !== "human")
      validation("Address a person in this workspace.");
    if (!question.options.includes(question.recommended))
      validation(
        "Set recommended to one exact value from options and explain it in reason.",
      );
    const due = deadlineFor(ctx, deadline);
    for (const value of Object.values(question).flat())
      if (typeof value === "string") requestText(value);
    const taskId = task === undefined ? null : (await getTask(ctx, task)).id;
    await assertRequestTaskVisible(ctx, taskId);
    await limitRequests(ctx);
    const row = await insertRequest(ctx, {
      ownerId: recipient.id,
      requesterId: ctx.actor.id,
      taskId,
      question,
      riskyFallback,
      deadline: due,
    });
    await notifyOwner(ctx, row);
    return asked(ctx, row);
  },
});

const reportPrompt = defineOp({
  name: "request.prompt",
  mcp: "code-only",
  kind: "write",
  summary:
    "Report a harness permission prompt. Called by installed hooks, not by agents.",
  input: z.strictObject({
    harness: z.enum(["claude", "codex", "gemini"]),
    machine: line(120),
    cwd: line(240),
    session: line(120),
    key: z.string().regex(/^[a-f0-9]{64}$/),
    label: line(
      160,
      "Safe prompt label. Omit command text and tool arguments.",
    ),
    choices: options.optional().describe("Claude single-select only."),
  }),
  async handler(ctx, { key, label, choices, ...location }) {
    const owner = await requestOwner(ctx);
    const [existing] = await ctx.db
      .select()
      .from(request)
      .where(
        and(eq(request.requesterId, ctx.actor.id), eq(request.promptKey, key)),
      );
    if (existing) return presentation(existing, ctx.now, ctx.origin);
    if (choices && location.harness !== "claude")
      validation("Only Claude questions accept remote answers.");
    for (const value of [label, ...(choices ?? []), ...Object.values(location)])
      requestText(value);
    await limitRequests(ctx);
    const row = await insertRequest(ctx, {
      ownerId: owner.id,
      requesterId: ctx.actor.id,
      promptKey: key,
      prompt: { ...location, interactive: !!choices },
      deadline: new Date(
        +ctx.now + (choices ? 30_000 : 3_600_000),
      ).toISOString(),
      question: {
        generatedCopy: {
          activity: "promptActivity",
          fallback: "promptFallback",
        },
        activity: t("en", "serverInbox.promptActivity"),
        blocker: `${location.harness} · ${location.machine}`,
        question: label,
        options: choices ?? [],
        recommended: "",
        reason: "",
        fallback: t("en", "serverInbox.promptFallback"),
      },
    });
    await notifyOwner(ctx, row);
    return presentation(row, ctx.now, ctx.origin);
  },
});

const requestCursor = alias(request, "request_cursor");

const claimer = alias(actor, "claimer");
function claimableNeeds(ctx: OpContext) {
  const agent = ctx.actor;
  const tags = agent.capabilityProfile?.tags ?? [];
  if (agent.kind !== "agent" || !agent.ownerId) return sql`false`;
  return and(
    isNotNull(request.handoff),
    or(
      and(
        or(
          eq(request.ownerId, agent.ownerId),
          sql`${request.handoff}->>'shared' = 'true'`,
        ),
        sql`${request.handoff}->>'target' is null`,
      ),
      sql`${request.handoff}->>'target' = ${agent.handle}`,
    ),
    sql`not coalesce((${request.handoff}->'returnedBy') ? ${agent.id}, false)`,
    // A need for handle@machine waits for that installation's session.
    sql`(${request.handoff}->>'connectionId' is null or ${request.handoff}->>'connectionId' = ${ctx.connectionId ?? null})`,
    ne(request.requesterId, agent.id),
    isNull(request.targetId),
    isNull(request.routedAt),
    unanswered,
    gt(request.deadline, ctx.now.toISOString()),
    // The one routing check for the taker, and an asker still active.
    exists(
      ctx.db
        .select({ id: claimer.id })
        .from(claimer)
        .where(and(eq(claimer.id, agent.id), routable(ctx, claimer))),
    ),
    exists(
      ctx.db
        .select({ id: claimer.id })
        .from(claimer)
        .where(and(eq(claimer.id, request.requesterId), activeActor(claimer))),
    ),
    requestTaskAvailable(request.taskId),
    or(
      inArray(sql`${request.handoff}->>'capability'`, tags),
      sql`${request.handoff}->>'capability' is null`,
    ),
  );
}

const pendingCrossOwnerTitle = t("en", "serverInbox.crossOwnerWaiting");

/** The need as handoffRoute weighs it. */
const needOf = (row: Request) => ({
  tag: row.handoff?.capability ?? null,
  sharedText: !!row.handoff?.shared && row.handoff.form === "text",
  question: row.handoff?.form === "question",
});

/**
 * Rule G: would this agent get the need without its owner's release? The
 * same handoffRoute that routes it decides; list, prime and claim ask here.
 */
async function releasedToMe(ctx: RunContext, row: Request) {
  if (ctx.actor.kind !== "agent" || !row.handoff) return false;
  // As stored now, as routing reads them: a profile may have changed, and
  // a disabled asker's need reaches nobody.
  const people = await ctx.db
    .select()
    .from(actor)
    .where(
      and(
        inArray(actor.id, [row.ownerId, ctx.actor.id, row.requesterId]),
        activeActor(),
      ),
    );
  const owner = people.find((item) => item.id === row.ownerId);
  const self = people.find((item) => item.id === ctx.actor.id);
  if (!owner || !self || !people.some((item) => item.id === row.requesterId))
    return false;
  const { tag, sharedText, question } = needOf(row);
  return handoffRoute(ctx, owner, self, tag, sharedText, question).then(
    (route) => !!route.decision,
    () => false,
  );
}

/**
 * Rule G: all that someone not yet a participant sees of a pending need,
 * built here only. Its text only when the need would reach this agent
 * without a release; never its thread, task or run.
 */
function pendingNeed(
  row: Request,
  from: string | undefined,
  readable: boolean,
) {
  return {
    id: row.id,
    from,
    form: row.handoff?.form,
    capability: row.handoff?.capability ?? null,
    deadline: row.deadline,
    need: readable ? row.question.question : pendingCrossOwnerTitle,
    ...(readable
      ? { why: row.question.activity, done: row.handoff?.evidenceNeeded }
      : {}),
  };
}

const list = defineOp({
  name: "request.list",
  kind: "read",
  summary: "Browse requests.",
  input: z.strictObject({
    id: recordId.optional(),
    task: taskRef.optional(),
    open: z.boolean().optional(),
    handoffs: z.boolean().optional(),
    outgoing: z
      .boolean()
      .optional()
      .describe("Yours and your agents' open asks."),
    available: z.boolean().optional().describe("Needs you can claim."),
    before: recordId.optional().describe("Cursor from the last page."),
    limit: z.number().int().min(1).max(50).optional(),
  }),
  async handler(ctx, input) {
    if (input.outgoing && input.available)
      validation("Choose outgoing or available requests.");
    const areas = await readAreas(ctx.db);
    const taskId =
      input.task === undefined
        ? undefined
        : (await getTask(ctx, input.task)).id;
    const limit = input.limit ?? 25;
    const target = ctx.db
      .$with("request_target")
      .as(ctx.db.select({ id: actor.id, handle: actor.handle }).from(actor));
    const rows = await ctx.db
      .with(target)
      .select({
        row: request,
        to: target.handle,
        from: actor.handle,
        task: task.num,
        taskTitle: task.title,
      })
      .from(request)
      .innerJoin(actor, eq(actor.id, request.requesterId))
      .leftJoin(task, eq(task.id, request.taskId))
      .leftJoin(target, eq(target.id, request.targetId))
      .where(
        and(
          input.outgoing
            ? and(
                or(
                  eq(request.requesterId, ctx.actor.id),
                  eq(actor.ownerId, ctx.actor.id),
                ),
                unanswered,
                isNull(request.closedAt),
                isNull(request.fallbackAt),
                gt(request.deadline, ctx.now.toISOString()),
                isNull(request.action),
                isNull(request.approval),
                isNull(request.prompt),
                isNull(request.recoveryRunId),
                requestTaskAvailable(request.taskId),
              )
            : input.available
              ? claimableNeeds(ctx)
              : requestParticipant(ctx),
          requestTaskVisibility(ctx, request.taskId),
          input.handoffs ? isNotNull(request.handoff) : undefined,
          visibleRequest(areas),
          input.id ? eq(request.id, input.id) : undefined,
          taskId ? eq(request.taskId, taskId) : undefined,
          input.open
            ? and(
                unanswered,
                requestTaskAvailable(request.taskId),
                or(
                  gt(request.deadline, ctx.now.toISOString()),
                  and(
                    isNull(request.approval),
                    isNull(request.prompt),
                    isNull(request.targetId),
                  ),
                ),
              )
            : undefined,
          input.before
            ? sql`(${request.createdAt}, ${request.id}) < (${ctx.db
                .select({
                  createdAt: requestCursor.createdAt,
                  id: requestCursor.id,
                })
                .from(requestCursor)
                .where(eq(requestCursor.id, input.before))})`
            : undefined,
        ),
      )
      .orderBy(desc(request.createdAt), desc(request.id))
      .limit(limit + 1);
    const page = rows.slice(0, limit);
    // Rule G: a need you may claim is not yet yours to read in full. It
    // comes back as the one allow-listed payload, under its own key.
    if (input.available)
      return {
        requests: [],
        available: await Promise.all(
          page.map(async ({ row, from }) =>
            pendingNeed(row, from, await releasedToMe(ctx, row)),
          ),
        ),
        before: rows.length > limit ? rows[limit - 1].row.id : null,
      };
    const origins = await answerOrigins(
      ctx,
      page.map(({ row }) => row),
    );
    return {
      requests: page.map(({ row, from, to, task, taskTitle }) => ({
        ...presentation(
          row,
          ctx.now,
          ctx.origin,
          ctx.actor.kind === "human" ? ctx.actor.id : undefined,
        ),
        // Whether it asks this viewer now (the Inbox role): a reader who is
        // asked nothing gets it read-only, never counted or in the pile.
        asksYou: requestRole(row, ctx.actor.id, ctx.now) === "blocker",
        answeredBy: (origins.get(row.id)?.by ?? null) as string | null,
        answeredVia: origins.get(row.id)?.via ?? null,
        // Names only, and only to the person the card was for.
        keyOutcome: (row.ownerId === ctx.actor.id
          ? (origins.get(row.id)?.keys ?? null)
          : null) as KeyOutcome | null,
        from,
        to,
        task,
        taskTitle,
      })),
      before: rows.length > limit ? rows[limit - 1].row.id : null,
    };
  },
});

async function clearInbox(ctx: RunContext, id: string, irreversible = false) {
  const [item] = await ctx.db
    .select()
    .from(inboxItem)
    .where(eq(inboxItem.requestId, id));
  if (item && !item.clearedAt)
    await ctx.audit.update(
      "inbox_item",
      item,
      {
        clearedAt: ctx.now.toISOString(),
        action: "answered",
      },
      irreversible,
    );
}

export async function closeTaskRequests(ctx: RunContext, taskId: string) {
  const active = await ctx.db
    .select()
    .from(request)
    .where(
      and(
        eq(request.taskId, taskId),
        isNull(request.closedAt),
        or(
          unanswered,
          and(eq(request.verdict, "yes"), isNull(request.consumedAt)),
        ),
      ),
    );
  const areas = await readAreas(ctx.db);
  for (const row of active)
    await requireRecordChange(ctx.db, async () => areas, "request", row, row);
  const now = ctx.now.toISOString();
  for (const row of active) {
    await ctx.audit.update(
      "request",
      row,
      {
        closedAt: now,
        answeredAt: row.answeredAt ?? now,
        answer: row.answeredAt
          ? row.answer
          : t("en", "serverInbox.requestTaskTrashed"),
        question: row.answeredAt
          ? undefined
          : questionWithCopy(row, { answer: "requestTaskTrashed" }),
      },
      true,
    );
    await clearInbox(ctx, row.id, true);
  }
}

function tookOverHandoff(ctx: OpContext, row: Request) {
  return (
    ctx.actor.kind === "human" &&
    row.targetId === ctx.actor.id &&
    takenOver(row)
  );
}

/**
 * The card's keys an answer names: each as collection/NAME, or a bare name
 * that only one collection on the card has. Null when one is not offered.
 */
function offeredKeys(offered: string[], chosen: string[]) {
  const picked: string[] = [];
  for (const key of chosen) {
    const hits = offered.filter((k) => k === key || k.endsWith(`/${key}`));
    if (hits.length !== 1) return null;
    picked.push(hits[0]);
  }
  return picked;
}

/** A reply in a hand-over's thread rather than a person's Inbox answer. */
function threadTurn(ctx: OpContext, row: Request) {
  if (!row.handoff || tookOverHandoff(ctx, row)) return false;
  if (ctx.actor.kind === "agent") return true;
  if (row.ownerId !== ctx.actor.id && row.reviewerId !== ctx.actor.id)
    return false;
  // A question's owner or reviewing owner is a participant: they reply and
  // settle it whether or not it is released. The release check stays on
  // agent replies (replyInThread → handoffRole).
  if (row.handoff.form === "question") return true;
  // A person who took the hand-over over answers it; no thread then.
  return (
    !!row.targetId &&
    !row.handoff.recoveredRunId &&
    releasedRequestDecisions.some((value) => value === row.decision)
  );
}

/** The thread and daily caps on replies between agents, with the way out. */
async function limitTurns(ctx: RunContext, row: Request) {
  const since = new Date(+ctx.now - 86_400_000).toISOString();
  const turns = sql`jsonb_array_elements(coalesce(${request.handoff}->'thread', '[]'::jsonb))`;
  const [today] = await ctx.db
    .select({
      count: sql<number>`count(*)::int`,
      first: sql<string | null>`min(turn->>'at')`,
    })
    .from(sql`${request}, lateral ${turns} as turn`)
    .where(
      // By who wrote each turn, also on hand-overs it no longer holds.
      and(
        gt(
          request.createdAt,
          new Date(+ctx.now - 8 * 86_400_000).toISOString(),
        ),
        sql`turn->>'actorId' = ${ctx.actor.id} and (turn->>'at')::timestamptz > ${since}::timestamptz`,
      ),
    );
  if ((today?.count ?? 0) >= dailyTurnCap)
    conflict(
      `Daily limit: ${dailyTurnCap} replies to other agents in 24 hours. The next one is possible at ${new Date(Date.parse(today?.first ?? since) + 86_400_000).toISOString()}. Hand the open point to your owner as one question (request.ask) instead.`,
    );
  const thread = row.handoff?.thread ?? [];
  const lastPerson = thread.findLastIndex((turn) => turn.person);
  if (thread.length - lastPerson - 1 >= threadTurnCap)
    conflict(
      `Thread limit: ${threadTurnCap} agent replies in a row on request ${row.id} without a person. Stop replying here and hand the open point to your owner as one question (request.ask with options, your recommendation and a fallback). A person's reply on this request starts a new count.`,
    );
}

/**
 * One reply on a hand-over: the asker answers, the receiver asks back, an
 * owner steps in. The release covers the whole thread; replies are not
 * requests and do not count toward the hourly budget. A final reply
 * settles the request. The other side hears it as a follow-up signal on
 * the same request.
 */
async function replyInThread(
  ctx: RunContext,
  row: Request,
  reply: string | undefined,
  final: boolean | undefined,
) {
  if (!reply) validation("Write your reply in reply.");
  const text = requestText(reply);
  if (state(row, ctx.now) !== "pending")
    conflict("This hand-over is closed. Read its outcome with request.list.");
  const handoff = found(row.handoff ?? undefined, "Hand-over");
  if (final && handoff.form !== "question")
    validation(
      "final settles only a question. Deliver work or a credential with request.deliver.",
    );
  // Which side you are follows the release and, for an installation
  // addressed as handle@machine, your session.
  const role = await handoffRole(ctx, row);
  const receiver = role === "receiver";
  const asker = role === "asker";
  if (ctx.actor.kind === "agent") {
    if (!asker && !receiver)
      forbidden(
        "Only the asker, the released receiver or their owners reply on this hand-over.",
      );
    await limitTurns(ctx, row);
  }
  const person = ctx.actor.kind === "human";
  const turn: HandoffTurn = {
    by: ctx.actor.handle,
    actorId: ctx.actor.id,
    at: ctx.now.toISOString(),
    text,
    side: person ? "owner" : receiver ? "receiver" : "asker",
    ...(person ? { person } : {}),
    ...(final ? { final } : {}),
  };
  const thread = [...(handoff.thread ?? []), turn];
  const updated = await ctx.audit.update("request", row, {
    handoff: { ...handoff, thread },
    ...(final ? { answer: text, answeredAt: ctx.now.toISOString() } : {}),
  });
  if (final) {
    // A question's answer stays on the request; its task gets no copy.
    await clearInbox(ctx, row.id);
    return presentation(updated, ctx.now, ctx.origin);
  }
  const released = releasedRequestDecisions.some(
    (value) => value === row.decision,
  );
  const recipients = [
    ...(asker || person
      ? [
          {
            id: released ? row.targetId : null,
            connectionId: handoff.connectionId,
          },
        ]
      : []),
    ...(receiver || person
      ? [
          {
            id: row.requesterId,
            connectionId: handoff.fromConnectionId,
          },
        ]
      : []),
  ];
  for (const recipient of recipients)
    if (recipient.id)
      await queueSignal(
        ctx.db,
        {
          agentId: recipient.id,
          taskId: row.taskId,
          requestId: row.id,
          actorId: ctx.actor.id,
          kind: "request_follow_up",
          message: `@${ctx.actor.handle} replied on request ${row.id}: ${text}`,
          connectionId: recipient.connectionId ?? null,
          at: ctx.now.toISOString(),
        },
        { chain: person ? undefined : { requestId: row.id } },
      );
  const run =
    row.runId &&
    (await ctx.db.query.agentRun.findFirst({
      where: eq(agentRun.id, row.runId),
    }));
  if (run && !asker) await wakeTaskSession(ctx.db, run, ctx.now);
  return presentation(updated, ctx.now, ctx.origin);
}

const answer = defineOp({
  name: "request.answer",
  kind: "write",
  summary: "Reply to a request.",
  positional: ["id", "reply"],
  input: z.strictObject({
    id: recordId,
    reply: handoffAnswer(
      "Option or text; thread reply on a handover.",
    ).optional(),
    final: z.boolean().optional().describe("Settles the handover."),
    credential: credentialValue.optional(),
    verdict: z.enum(["yes", "change", "no"]).optional(),
    // collection/NAME, as long as key.request allows.
    approvedKeys: z
      .array(line(161))
      .max(64)
      .optional()
      .describe("Subset of the key review to release; all on yes."),
    selections: selectionList
      .describe("Chosen options, or one answer per clarification.")
      .optional(),
  }),
  async handler(
    ctx,
    { id, reply, credential, verdict, selections, approvedKeys, final },
  ) {
    const row = await requestById(ctx, id, true);
    if (threadTurn(ctx, row)) {
      if (credential || verdict || selections || approvedKeys)
        validation("Reply on a hand-over with reply and, to settle it, final.");
      return replyInThread(ctx, row, reply, final);
    }
    if (final) validation("Only a reply on a hand-over takes final.");
    if (reply !== undefined)
      reply = z
        .strictObject({ reply: line(fieldLimits.requestReply) })
        .parse({ reply }).reply;
    if (
      ctx.actor.kind !== "human" ||
      (row.ownerId !== ctx.actor.id && !tookOverHandoff(ctx, row))
    )
      forbidden("Only the addressed person can answer this question.");
    if (
      !reply &&
      !credential &&
      !verdict &&
      !selections &&
      ctx.via === "slack" &&
      ctx.slackAnswerText
    ) {
      reply = ctx.slackAnswerText;
    }
    if (row.handoff?.returnedAt && !row.targetId)
      conflict("This handoff was returned. Reoffer it as a new request.");
    if (tookOverHandoff(ctx, row)) {
      if (state(row, ctx.now) === "fallback")
        conflict("This delivery has expired.");
      if ((row.handoff?.form === "credential") !== !!credential)
        validation(
          "Deliver the requested form. Use the private credential field for credentials.",
        );
    } else if (row.handoff && row.targetId)
      conflict("Use request.decide to review an agent handoff.");
    const review = row.approval?.review;
    const approved =
      review && approvedKeys && offeredKeys(review.keys, approvedKeys);
    if (
      approvedKeys &&
      (!approved ||
        verdict !== "yes" ||
        new Set(approved).size !== approved.length)
    )
      validation("Choose only keys offered on this card.");
    const keySelection = review
      ? verdict === "yes"
        ? review.keys.filter((k) => !approved || approved.includes(k))
        : []
      : undefined;
    if (row.approval) {
      if (row.approval.resource === "ssh" && ctx.actor.role !== "owner")
        forbidden("Only the workspace owner can confirm an SSH fingerprint.");
      if (
        !verdict ||
        credential ||
        selections ||
        (verdict === "change" && !reply)
      )
        validation("Choose yes, no or change. Add a short note for change.");
      if (state(row, ctx.now) === "fallback")
        conflict("This approval expired. Ask for approval again.");
      if (verdict === "yes") {
        if (!row.approval.payload)
          conflict("Ask again with a frozen action payload.");
        const [requester] = await ctx.db
          .select()
          .from(actor)
          .where(eq(actor.id, row.requesterId));
        if (
          !requester ||
          requester.disabledAt ||
          (await effectiveActionMode(
            ctx,
            row.approval.payload.kind,
            requester,
          )) === "never"
        )
          forbidden("This agent’s action policy forbids the step.");
      }
    } else if (verdict && !(row.action && verdict === "no"))
      validation("Only a Freigabe takes a verdict.");
    // A takeover is done (reply Erledigt) or cannot be done: verdict no with
    // the reason as reply. Either releases the agent that waits on it.
    if (
      row.action &&
      (credential ||
        selections ||
        (verdict === "no" ? !reply?.trim() : reply !== "Erledigt"))
    )
      validation(
        "Confirm the action with reply Erledigt, or send verdict no with the reason as reply.",
      );
    if (row.clarify) {
      if (
        !selections ||
        selections.length !== row.clarify.length ||
        selections.some(
          (value, index) => !row.clarify?.[index].options.includes(value),
        ) ||
        reply ||
        credential
      )
        validation("Choose one exact option per clarification in order.");
    } else if (row.question.multiple) {
      if (reply || credential)
        validation("Use selections for multiple choice.");
      selections = selectedOptions(row.question.options, selections);
    } else if (selections) validation("This question takes a single answer.");
    if (!row.approval && !row.clarify && !selections && !reply && !credential)
      validation("Provide reply or use the private credential field.");
    if (row.prompt && credential)
      validation("Answer harness prompts in words or in the terminal.");
    if (row.prompt?.interactive && state(row, ctx.now) === "fallback")
      conflict(
        "The hook is no longer waiting. Answer in the original terminal.",
      );
    if (row.prompt && !row.prompt.interactive && reply !== "Gesehen")
      validation(
        "Acknowledge this alert with Gesehen. Answer the prompt in the original terminal.",
      );
    if (row.answeredAt) {
      if (
        !credential &&
        !row.secretRef &&
        row.answer === (reply ?? null) &&
        row.verdict === (verdict ?? null) &&
        JSON.stringify(row.selections) ===
          JSON.stringify(keySelection ?? selections ?? null)
      )
        return presentation(row, ctx.now, ctx.origin);
      conflict("This question already has an answer.");
    }
    if (credential && row.handoff && state(row, ctx.now) !== "pending")
      conflict("This delivery has expired.");
    if (credential && reply?.includes(credential))
      validation("Keep the credential out of the reply text.");
    const text = reply ? requestText(reply) : null;
    if (row.handoff?.slot) {
      if (!credential) validation("This delivery requires a credential.");
      if (state(row, ctx.now) !== "pending")
        conflict("This delivery has expired.");
    }
    if (row.recoveryRunId) {
      if (credential || state(row, ctx.now) !== "pending")
        conflict("This recovery card is closed or invalid.");
      await applyRecovery(ctx, row, reply);
    }
    const secretRef = credential
      ? await deliverCredential(ctx, row, credential)
      : null;
    const result = await ctx.audit.update("request", row, {
      secretRef,
      verdict,
      selections: keySelection ?? selections,
      fallbackAt: state(row, ctx.now) === "fallback" ? row.deadline : null,
      answer: text,
      answerText:
        ctx.via === "slack" && ctx.slackAnswerText !== undefined
          ? requestText(ctx.slackAnswerText)
          : undefined,
      answeredAt: ctx.now.toISOString(),
    });
    if (review && keySelection)
      await applyKeyReview(ctx, row, keySelection, text ?? undefined);
    if (row.handoff)
      await taskReceipt(ctx, row, credential ? "secret" : "done");
    if (row.clarify && selections && row.taskId) {
      const answered = row.clarify.map((question, index) => ({
        question: question.question,
        answer: selections[index],
        askedBy: row.requesterId,
        answeredBy: ctx.actor.id,
        requestId: row.id,
      }));
      if (row.question.handoffRequestId) {
        const parent = await ctx.db.query.request.findFirst({
          where: eq(request.id, row.question.handoffRequestId),
        });
        if (parent?.handoff)
          await appendHandoffRunText(
            ctx,
            parent,
            answered
              .map(({ question, answer }) => `${question} → ${answer}`)
              .join("\n"),
            { runId: row.runId ?? undefined },
          );
      } else {
        const [linked] = await ctx.db
          .select()
          .from(task)
          .where(eq(task.id, row.taskId));
        if (linked) {
          const previous = (linked.clarifications ?? []).filter(
            (entry) =>
              !answered.some((item) => item.question === entry.question),
          );
          await ctx.audit.update("task", linked, {
            clarifications: [...previous, ...answered].slice(-6),
            updatedAt: ctx.now.toISOString(),
          });
          const wsLanguage = await resolvedWorkspaceLanguage(ctx.db);
          for (const entry of answered)
            await ctx.audit.insert("comment", {
              taskId: linked.id,
              authorId: ctx.actor.id,
              body: t(wsLanguage, "serverInbox.clarifiedComment", {
                question: entry.question,
                answer: entry.answer,
              }),
              kind: "answer",
            });
        }
      }
    }
    await clearInbox(ctx, id);
    return presentation(result, ctx.now, ctx.origin, ctx.actor.id);
  },
});

async function escalateHandoff(ctx: RunContext, row: Request, expired = false) {
  if (!row.handoff) return row;
  const blocker = expired ? "handoffDeadlineExpired" : "handoffNoAgent";
  const updated = await ctx.audit.update("request", row, {
    targetId: null,
    reviewerId: null,
    decision: null,
    routedAt: null,
    decidedAt: null,
    handoff: { ...row.handoff, ownerNotifiedAt: ctx.now.toISOString() },
    question: {
      ...questionWithCopy(row, { blocker }),
      blocker: expired
        ? t("en", "serverInbox.handoffDeadlineExpired")
        : t("en", "serverInbox.handoffNoAgent", {
            capability: row.handoff.capability ?? "",
          }),
    },
  });
  const owner = await ctx.db.query.actor.findFirst({
    where: and(eq(actor.id, row.ownerId), isNull(actor.disabledAt)),
  });
  if (owner && (await canSeeRequestTask({ ...ctx, actor: owner }, row.taskId)))
    await notifyOwner(ctx, updated, true);
  else await clearInbox(ctx, row.id);
  return updated;
}

/** Questions end at their deadline in the request and the feed, never on a card. */
const isQuestion = (row: Request) => row.handoff?.form === "question";

/** A need for one named agent: it never escalates to its owner's Inbox. */
const isNamed = (row: Request) => !!row.handoff?.target;

async function persistFallback(ctx: RunContext, row: Request) {
  // Only a capability-only need goes to the owner at its deadline (routed
  // and undelivered, or never offered), as in the sweep. A named need ends
  // in the asker's outcome; the asking agent decides whether to ask its owner.
  // A takeover past its deadline ends with its fallback, as answering it
  // does: it stays the person's record and asks nobody (Inbox role, push).
  if (
    row.handoff &&
    !takenOver(row) &&
    !isQuestion(row) &&
    !isNamed(row) &&
    (row.targetId || !row.handoff.ownerNotifiedAt)
  )
    row = await escalateHandoff(ctx, row, true);
  const settled = await ctx.audit.update("request", row, {
    fallbackAt: row.deadline,
  });
  if (row.prompt || row.approval || isQuestion(row) || isNamed(row))
    await clearInbox(ctx, row.id);
  await ctx.audit.flush("Applied request deadline fallback.");
  return settled;
}

type RequestWaitRow = ReturnType<typeof presentation> & {
  outcomeCursor: number | null;
  followUp?: Awaited<ReturnType<typeof unreadRequestFollowUps>>[number];
  followUps?: Awaited<ReturnType<typeof unreadRequestFollowUps>>;
};

async function settleWaitDeadline(
  ctx: RunContext,
  id: string,
): Promise<RequestWaitRow> {
  if (ctx.readonly)
    forbidden("Use a writable connection to settle this request deadline.");
  const { result, events } = await writeTransaction(ctx.db, async (db) => {
    const now = ctx.clock?.() ?? ctx.now;
    const row = await requestById({ ...ctx, db }, id);
    if (row.requesterId !== ctx.actor.id)
      forbidden("Only the requester can wait for this answer.");
    const audit = new Audit(db, {
      actorId: ctx.actor.id,
      via: ctx.via,
      op: "request.wait",
      at: now.toISOString(),
      proposed: false,
    });
    const updated =
      !row.fallbackAt && state(row, now) === "fallback"
        ? await persistFallback({ ...ctx, db, now, audit }, row)
        : row;
    return {
      result: {
        ...presentation(updated, now, ctx.origin),
        outcomeCursor: await outcomeCursor({ ...ctx, db }, id),
      },
      events: audit.events,
    };
  });
  const jobs = ctx.afterCommit.splice(0);
  const publish = (db = ctx.db) => {
    ctx.bus?.publish(events);
    for (const job of jobs) {
      const delivery = job(db);
      if (ctx.background) ctx.background(delivery);
      else
        void delivery.catch(() =>
          console.error("Request deadline notification failed."),
        );
    }
  };
  if (ctx.deferred) ctx.deferred.push(publish);
  else publish();
  return result;
}

/** Records a question back from the addressed person inside the delivery transaction. */
export async function recordRequestFollowUp(
  ctx: OpContext,
  id: string,
  question: string,
) {
  const row = await requestById(ctx, id, true);
  if (
    ctx.actor.kind !== "human" ||
    (row.ownerId !== ctx.actor.id && !tookOverHandoff(ctx, row))
  )
    forbidden("Only the addressed person can follow up on this request.");
  if (row.answeredAt) conflict("This request already has an answer.");
  const text = requestText(
    z
      .string()
      .max(40_000)
      .refine((value) => !!value.trim())
      .parse(question),
  );
  await queueSignal(ctx.db, {
    agentId: row.requesterId,
    taskId: row.taskId,
    requestId: row.id,
    kind: "request_follow_up",
    actorId: ctx.actor.id,
    message: text,
    // Back to the session that asked, like every follow-up.
    connectionId: row.handoff?.fromConnectionId ?? null,
    at: ctx.now.toISOString(),
  });
  const run =
    row.runId &&
    (await ctx.db.query.agentRun.findFirst({
      where: eq(agentRun.id, row.runId),
    }));
  if (run) await wakeTaskSession(ctx.db, run, ctx.now);
  ctx.deferred?.push(() =>
    ctx.bus?.publish([
      {
        entity: "request",
        id: row.id,
        op: "request.follow_up",
        actorId: ctx.actor.id,
        audience: [ctx.actor.id, row.requesterId],
      },
    ]),
  );
}

const wait = defineOp({
  name: "request.wait",
  kind: "read",
  summary: "Poll up to 12s for answers, keys or events.",
  positional: ["id"],
  input: z.strictObject({
    id: recordId.optional(),
    since: z.number().int().nonnegative().optional(),
    seconds: z.number().int().min(0).max(12).optional(),
  }),
  async handler(ctx, { id, since, seconds = 12 }) {
    if (!id) return waitForAgentEvents(ctx, since ?? 0, seconds);
    const now = () => ctx.clock?.() ?? ctx.now;
    const readKeyRequest = () =>
      keyRequesterStatus(ctx.db, id, ctx.actor.id, now(), ctx.origin);
    const keys = await readKeyRequest();
    if (keys) {
      if (since !== undefined)
        validation("A key batch does not take a follow-up cursor.");
      if (!(await isAreaOn(ctx.db, "keys"))) throw areaDisabled("keys");
      const related = new Set<string>();
      return waitForUpdate(
        ctx,
        seconds,
        (event) => related.has(event.id) || event.op === "sweep",
        () =>
          writeTransaction(ctx.db, async (db) => {
            const batch = found(
              (await keyRequesterStatus(
                db,
                id,
                ctx.actor.id,
                now(),
                ctx.origin,
              )) ?? undefined,
              "Request",
            );
            for (const item of batch.items) {
              related.add(item.id);
              if (item.reviewId) related.add(item.reviewId);
            }
            return {
              ...batch,
              ...(batch.pending.length
                ? {}
                : {
                    outcomeCursor: await outcomeCursor(
                      { ...ctx, db },
                      id,
                      true,
                    ),
                  }),
            };
          }),
        (batch) =>
          batch.pending.length ? Date.parse(batch.deadline) - +now() : 0,
      );
    }
    const result = await waitForUpdate(
      ctx,
      seconds,
      (event) => event.entity === "request" && event.id === id,
      () =>
        writeTransaction(ctx.db, async (db): Promise<RequestWaitRow> => {
          const snapshot = { ...ctx, db };
          const row = await requestById(snapshot, id);
          // The released receiver of a hand-over waits for the asker's replies too.
          const role = await handoffRole(snapshot, row);
          if (role !== "asker" && role !== "receiver" && role !== "returned")
            forbidden("Only the requester can wait for this answer.");
          const current: RequestWaitRow = {
            ...presentation(row, now(), ctx.origin),
            outcomeCursor: await outcomeCursor(snapshot, id),
          };
          const followUps = await unreadRequestFollowUps(
            snapshot,
            id,
            since ?? 0,
          );
          if (followUps.length) {
            current.followUp = followUps[0];
            current.followUps = followUps;
          }
          return current;
        }),
      (row) =>
        row.state === "pending" &&
        row.status !== "rejected" &&
        row.status !== "canceled" &&
        !row.followUp
          ? Date.parse(row.deadline) - +(ctx.clock?.() ?? ctx.now)
          : 0,
    );
    if (
      result.state === "fallback" &&
      !result.fallbackAt &&
      result.requesterId === ctx.actor.id
    ) {
      const settled = await settleWaitDeadline(ctx, id);
      await ctx.revalidate?.();
      return {
        ...settled,
        ...(result.followUps && {
          followUp: result.followUp,
          followUps: result.followUps,
        }),
      };
    }
    return result;
  },
});

const acknowledge = defineOp({
  name: "request.ack",
  kind: "write",
  summary: "Mark an outcome as read.",
  positional: ["id", "outcome"],
  input: z.strictObject({
    id: recordId,
    outcome: z.enum(["fallback", "answered"]),
  }),
  async handler(ctx, { id, outcome }) {
    const keys = await keyRequesterStatus(
      ctx.db,
      id,
      ctx.actor.id,
      ctx.now,
      ctx.origin,
    );
    if (keys) {
      if (!(await isAreaOn(ctx.db, "keys"))) throw areaDisabled("keys");
      if (keys.pending.length || outcome !== "answered")
        conflict(
          "Read the decided key request, then acknowledge it as answered.",
        );
      const cards = await ctx.db
        .select()
        .from(request)
        .where(and(eq(request.requesterId, ctx.actor.id), eq(keyBatchRef, id)));
      for (const card of cards)
        if (card.acknowledged !== outcome)
          await ctx.audit.update("request", card, { acknowledged: outcome });
      return { id, outcome };
    }
    let row = await requestById(ctx, id);
    if (row.requesterId !== ctx.actor.id)
      forbidden("Only the requester can acknowledge this outcome.");
    if (state(row, ctx.now) !== outcome)
      conflict("The outcome changed. Read the current request.");
    if (outcome === "fallback" && !row.fallbackAt)
      row = await persistFallback(ctx, row);
    if (row.acknowledged !== outcome)
      await ctx.audit.update("request", row, {
        acknowledged: outcome,
        ...(outcome === "fallback" ? { fallbackAt: row.deadline } : {}),
      });
    return { id, outcome };
  },
});

export async function requestBriefing(ctx: OpContext) {
  const now = ctx.now.toISOString();
  const group = sql`coalesce(${keyBatchRef}, ${request.id}::text)`;
  const candidates = ctx.db
    .selectDistinctOn([group], { id: request.id })
    .from(request)
    .where(
      and(
        eq(request.requesterId, ctx.actor.id),
        isNull(request.promptKey),
        visibleRequest(await readAreas(ctx.db)),
        requestTaskVisibility(ctx, request.taskId),
        or(
          and(
            unanswered,
            lte(request.deadline, now),
            or(
              isNull(request.acknowledged),
              ne(
                request.acknowledged,
                sql`case when ${keyBatchRef} is null then 'fallback' else 'answered' end`,
              ),
            ),
          ),
          and(
            or(
              isNull(request.acknowledged),
              ne(request.acknowledged, "answered"),
            ),
            lte(request.answeredAt, now),
          ),
        ),
      ),
    )
    .orderBy(group, desc(request.createdAt));
  const rows = await ctx.db
    .select()
    .from(request)
    .where(inArray(request.id, candidates))
    .orderBy(desc(request.createdAt))
    .limit(21);
  return (
    await Promise.all(
      rows.map(async (row) => {
        const batch = keyReviewBatch(row.approval);
        if (!batch) return presentation(row, ctx.now, ctx.origin);
        const keys = await keyRequesterStatus(
          ctx.db,
          batch,
          ctx.actor.id,
          ctx.now,
        );
        return keys && !keys.pending.length ? keys : null;
      }),
    )
  ).filter((row) => row !== null);
}

/** A machine-specific release ends with its grant. Only a fresh owner decision may select another installation. */
export async function reopenInstallationHandoffs(
  ctx: RunContext,
  connectionId: string,
) {
  const rows = await ctx.db
    .select({ row: request, ownerId: actor.ownerId })
    .from(request)
    .innerJoin(actor, eq(actor.id, request.targetId))
    .where(
      and(
        sql`${request.handoff}->>'connectionId' = ${connectionId}`,
        inArray(request.decision, [...releasedRequestDecisions]),
        unanswered,
        isNull(request.closedAt),
        isNull(request.fallbackAt),
        gt(request.deadline, ctx.now.toISOString()),
      ),
    );
  for (const { row, ownerId } of rows) {
    if (!row.handoff || !ownerId) continue;
    const audit = ctx.audit.sibling();
    audit.restrictTo([row.ownerId, ownerId]);
    const held = await audit.update("request", row, {
      handoff: { ...row.handoff, ownerNotifiedAt: ctx.now.toISOString() },
      reviewerId: ownerId,
      decision: null,
      decidedAt: null,
      autonomy: null,
      question: {
        ...questionWithCopy(row, {
          blocker: "handoffInstallationDisconnected",
        }),
        blocker: t("en", "serverInbox.handoffInstallationDisconnected"),
      },
    });
    const owner = await activeRecipient(ctx.db, ownerId);
    if (owner && (await mayLearn(ctx.db, owner, { taskId: row.taskId })))
      await notifyOwner({ ...ctx, audit }, held, true);
    await audit.flush("Reopen the handoff for a new installation release.");
    ctx.audit.adopt(audit);
  }
}

async function reviewExpiredReleases(ctx: RunContext, filter?: SQLWrapper) {
  const owner = alias(actor, "receiving_owner");
  const queued = await ctx.db
    .select({ row: request, receivingOwner: owner })
    .from(request)
    .innerJoin(actor, eq(actor.id, request.targetId))
    .innerJoin(owner, eq(owner.id, actor.ownerId))
    .where(
      and(
        filter,
        isNull(owner.disabledAt),
        isNull(actor.disabledAt),
        eq(request.decision, "standing"),
        unanswered,
        isNull(request.closedAt),
        isNull(request.fallbackAt),
        gt(request.deadline, ctx.now.toISOString()),
        requestTaskAvailable(request.taskId),
        sql`not ${authorizedRelease(ctx.now, request.id)}`,
        sql`not exists (select 1 from ${task} work where work.id::text=${request.handoff}->>'workTaskId' and
        (work.uncertain_run_id is not null or exists(select 1 from ${agentRun} active where active.task_id=work.id
          and active.ended_at is null and active.first_launched_at is not null and active.state in ('running','needs_input'))))`,
      ),
    )
    .limit(100);
  for (const { row, receivingOwner } of queued) {
    if (
      !(await canSeeRequestTask({ ...ctx, actor: receivingOwner }, row.taskId))
    )
      continue;
    const held = await ctx.audit.update("request", row, {
      handoff: row.handoff && {
        ...row.handoff,
        ownerNotifiedAt: ctx.now.toISOString(),
      },
      reviewerId: receivingOwner.id,
      decision: null,
      decidedAt: null,
      autonomy: null,
    });
    await notifyOwner(ctx, held, true);
  }
}

export async function sweepRequests(ctx: RunContext) {
  const areas = await readAreas(ctx.db);
  await reviewExpiredReleases(ctx);
  await rerouteUnavailableHandoffs(ctx);
  const unmatched = await ctx.db
    .select()
    .from(request)
    .where(
      and(
        isNotNull(request.handoff),
        isNull(request.targetId),
        unanswered,
        isNull(request.fallbackAt),
        // Capability only: a named target, online or not, is no card.
        sql`${request.handoff}->>'ownerNotifiedAt' is null and ${request.handoff}->>'capability' is not null and ${request.handoff}->>'target' is null`,
        // A question nobody takes waits for its deadline, without a card.
        sql`${request.handoff}->>'form' <> 'question'`,
        sql`${ctx.now.toISOString()}::timestamptz >= least(${request.createdAt} + interval '10 minutes', ${request.createdAt} + (${request.deadline} - ${request.createdAt}) / 2)`,
        requestTaskAvailable(request.taskId),
      ),
    )
    .limit(100);
  for (const row of unmatched) await escalateHandoff(ctx, row);
  const push = ctx.push ?? configuredPush;
  if (push) {
    const near = await ctx.db
      .select()
      .from(request)
      .where(
        and(
          eq(request.riskyFallback, true),
          visibleRequest(areas),
          isNull(request.remindedAt),
          unanswered,
          gt(request.deadline, ctx.now.toISOString()),
          lte(request.deadline, new Date(+ctx.now + 5 * 60_000).toISOString()),
          lte(request.createdAt, new Date(+ctx.now - 2 * 60_000).toISOString()),
        ),
      )
      .limit(25);
    for (const row of near) {
      const [recipient] = await ctx.db
        .select()
        .from(actor)
        .where(eq(actor.id, row.ownerId));
      if (
        !recipient ||
        recipient.disabledAt ||
        !(await canSeeRequestTask({ ...ctx, actor: recipient }, row.taskId))
      )
        continue;
      await ctx.audit.update("request", row, {
        remindedAt: ctx.now.toISOString(),
      });
      await ctx.audit.flush("Scheduled one deadline reminder.");
      ctx.afterCommit.push(async (db) => {
        const current = await db.query.request.findFirst({
          where: and(eq(request.id, row.id), unanswered),
        });
        if (!current) return;
        await sendPush(db, push, row.ownerId, (language) => ({
          title: t(language, "serverPush.requestExpiringTitle"),
          body: renderSshApproval(renderRequestCopy(row, language), language)
            .question.question,
          path: `/inbox?r=${row.id}`,
          tag: `zack-request-${row.id}`,
        }));
      });
    }
  }
  const due = await ctx.db
    .select()
    .from(request)
    .where(
      and(
        unanswered,
        isNull(request.fallbackAt),
        visibleRequest(areas),
        lte(request.deadline, ctx.now.toISOString()),
      ),
    )
    .limit(100);
  for (const row of due) await persistFallback(ctx, row);
}

const routedTarget = alias(actor, "routed_target");

export async function rerouteUnavailableHandoffs(
  ctx: RunContext,
  targetId?: string,
) {
  const unavailable = await ctx.db
    .select({ row: request, recipient: actor })
    .from(request)
    .innerJoin(actor, eq(actor.id, request.ownerId))
    .where(
      and(
        targetId ? eq(request.targetId, targetId) : isNotNull(request.targetId),
        // A need for one named agent waits for it; only a disabled or
        // removed target (targetId set) sends it back.
        targetId ? undefined : sql`${request.handoff}->>'target' is null`,
        unanswered,
        gt(request.deadline, ctx.now.toISOString()),
        requestTaskAvailable(request.taskId),
        sql`exists(select 1 from ${actor} assignee where assignee.id=${request.targetId} and assignee.kind='agent')`,
        targetId
          ? undefined
          : sql`not (${request.decision} is null and ${request.reviewerId} is not null and ${request.handoff}->>'ownerNotifiedAt' is not null)`,
        // An active run or its recovery card owns this work. Clearing the route here
        // would discard the original request before the owner can choose a successor.
        sql`not exists (
          select 1 from ${task} work
          where work.id::text = ${request.handoff}->>'workTaskId' and
            (work.uncertain_run_id is not null or exists (
              select 1 from ${agentRun} active where active.task_id=work.id
                and active.ended_at is null and active.state in ('running','needs_input')
            ))
        )`,
        notExists(
          ctx.db
            .select({ id: routedTarget.id })
            .from(routedTarget)
            .where(
              and(
                eq(routedTarget.id, request.targetId),
                routable(ctx, routedTarget),
              ),
            ),
        ),
      ),
    )
    .limit(100);
  for (const { row, recipient } of unavailable) {
    const rerouted = await ctx.audit.update("request", row, {
      handoff: row.handoff && {
        ...row.handoff,
        ownerNotifiedAt: ctx.now.toISOString(),
      },
      targetId: null,
      reviewerId: null,
      routedAt: null,
      decision: null,
      autonomy: null,
      decidedAt: null,
      question: {
        ...questionWithCopy(row, { blocker: "handoffAgentOffline" }),
        blocker: t("en", "serverInbox.handoffAgentOffline"),
      },
    });
    if (
      !isQuestion(row) &&
      !recipient.disabledAt &&
      (await canSeeRequestTask({ ...ctx, actor: recipient }, row.taskId))
    )
      await notifyOwner(ctx, rerouted, true);
    // Nobody new decides: the former reviewer's card goes with the route.
    else await clearInbox(ctx, row.id);
  }
}

/**
 * Whether an owner may approve this need for good (a standing decision):
 * work within one person, or shared text across owners; never a question.
 */
const mayStand = (need: ReturnType<typeof needOf>, cross: boolean) =>
  !need.question && (!cross || need.sharedText);

async function handoffRoute(
  ctx: OpContext,
  owner: OpContext["actor"],
  target: OpContext["actor"],
  tag: string | null,
  sharedText = false,
  question = false,
) {
  if (!target.ownerId) forbidden("This agent needs an active owner.");
  // The circle rule from records.ts: across people, the receiver's person reviews.
  const cross = !samePerson(owner, target);
  const [recipient] = cross
    ? await ctx.db
        .select()
        .from(actor)
        .where(
          and(
            eq(actor.id, target.ownerId),
            isNull(actor.disabledAt),
            eq(actor.kind, "human"),
          ),
        )
    : [owner];
  if (!recipient) forbidden("This agent needs an active owner.");
  const grant =
    cross &&
    sharedText &&
    target.capabilityProfile?.shared?.some(
      (entry) =>
        entry.ownerId === owner.id &&
        entry.tag === tag &&
        !!entry.expiresAt &&
        entry.expiresAt > ctx.now.toISOString(),
    );
  // A question needs no release from the receiving owner while their agent
  // takes questions from the workspace; "approval" holds even their own.
  const rule = question
    ? (target.capabilityProfile?.questions ?? "workspace")
    : "own";
  const automatic =
    ownerPreset(recipient) !== "approval" &&
    rule !== "approval" &&
    (!cross || grant || rule === "workspace");
  // A question rides on the owner's question rule (a preset), never on a
  // standing grant for its tag: that grant covers work.
  const decision: Request["decision"] = automatic
    ? mayStand({ tag, sharedText, question }, cross) &&
      (grant ||
        (tag &&
          target.capabilityProfile?.allowed.includes(tag) &&
          (target.capabilityProfile.allowedUntil?.[tag] ?? "") >
            ctx.now.toISOString()))
      ? "standing"
      : "preset"
    : null;
  return {
    targetId: target.id,
    routedAt: ctx.now.toISOString(),
    reviewerId: cross || !automatic ? target.ownerId : null,
    decision,
    autonomy: automatic ? ownerPreset(recipient) : null,
    decidedAt: automatic ? ctx.now.toISOString() : null,
  };
}

/**
 * The key a credential need names, as relatedKeyActivity takes it: its
 * collection's bundle is the one the asker already asks; others that store
 * the name are worth knowing. A bare name excludes none.
 */
async function requestedKey(ctx: OpContext, ref: string) {
  const { collection, name } = storedKeyRef(ref, personOf(ctx.actor));
  const [bundle] = collection
    ? await ctx.db
        .select({ id: keyBundle.id })
        .from(keyBundle)
        .where(
          and(eq(keyBundle.name, collection), isNull(keyBundle.archivedAt)),
        )
    : [];
  return { bundleId: bundle?.id ?? "-", name };
}

const handoff = defineOp({
  name: "request.handoff",
  kind: "write",
  summary: "File a need for an agent (target) or capability.",
  input: z.strictObject({
    idempotencyKey: z
      .string()
      .trim()
      .min(1)
      .max(128)
      .optional()
      .describe("Reuse on retry to return the same handoff."),
    need: line(300, "What you need."),
    why: line(300, "Why it is needed."),
    done: line(300, "What shows that it is done."),
    form: z
      .enum(["text", "credential", "question"])
      .describe("question: thread replies, never a task."),
    capability: slug.optional().describe("Exact capability tag."),
    target: z
      .string()
      .regex(
        /^@?[a-z0-9][a-z0-9-]{0,79}(?:@[A-Za-z0-9][A-Za-z0-9._-]{0,119})?$/,
      )
      .optional()
      .describe("handle or handle@machine"),
    key: z
      .string()
      .regex(/^(?:[a-z0-9][a-z0-9-]{0,79}\/)?[A-Z][A-Z0-9_]{0,79}$/)
      .optional(),
    shared: z.boolean().optional().describe("Offer to other owners' agents."),
    slot: slug.optional().describe("Registered write-only credential target."),
    deadline: datetime,
    task: taskRef.optional(),
  }),
  async handler(ctx, input) {
    const owner = await requestOwner(ctx);
    if (input.idempotencyKey) {
      const existing = await ctx.db.query.request.findFirst({
        where: and(
          eq(request.requesterId, ctx.actor.id),
          eq(request.handoffKey, input.idempotencyKey),
        ),
      });
      if (existing) return handedOff(ctx, existing);
    }
    if (!input.target && !input.capability)
      validation("Provide a target agent or a capability tag.");
    if (input.key && input.form !== "credential")
      validation("key names the key a credential need is for.");
    const address = input.target ? splitAddress(input.target) : null;
    // `handle@machine` names one installation, resolved and stored now.
    const installation = address?.machine
      ? await resolveInstallation(
          ctx,
          await getActor(ctx, address.handle),
          address.machine,
        )
      : null;
    // Your own agent is addressable only as another installation.
    const self = address?.handle === ctx.actor.handle;
    if (
      self &&
      (!installation ||
        !ctx.connectionId ||
        installation.connectionId === ctx.connectionId)
    )
      validation(
        "Address your own agent only on another machine: handle@machine as connection.list shows it, from a connected session.",
      );
    if (input.shared && !input.capability)
      validation("Shared needs require an exact capability.");
    if (input.slot) {
      if (input.form !== "credential") validation("A slot takes a credential.");
      requestSlot(input.slot);
    }
    const due = deadlineFor(ctx, input.deadline);
    for (const value of [input.need, input.why, input.done]) requestText(value);
    const taskId =
      input.task === undefined ? null : (await getTask(ctx, input.task)).id;
    await assertRequestTaskVisible(ctx, taskId);
    const tag = input.capability;
    const [target] = await ctx.db
      .select()
      .from(actor)
      .where(
        and(
          address
            ? eq(actor.handle, address.handle)
            : input.shared
              ? undefined
              : eq(actor.ownerId, owner.id),
          eq(actor.kind, "agent"),
          isNotNull(actor.ownerId),
          self ? undefined : ne(actor.id, ctx.actor.id),
          tag ? sql`${actor.capabilityProfile}->'tags' ? ${tag}` : undefined,
          routable(ctx),
        ),
      )
      .orderBy(
        desc(sql`${actor.ownerId} = ${owner.id}`),
        desc(
          sql`coalesce((${actor.capabilityProfile}->'shared') @> ${JSON.stringify([{ ownerId: owner.id, tag }])}::jsonb,false)`,
        ),
        actor.handle,
      )
      .limit(1);
    const route =
      target && (await canSeeRequestTask({ ...ctx, actor: target }, taskId))
        ? await handoffRoute(
            ctx,
            owner,
            target,
            tag ?? null,
            input.shared && input.form === "text",
            input.form === "question",
          )
        : undefined;
    await limitRequests(ctx);
    const blocker = route ? "handoffAgentCanTakeOver" : "handoffWaitingAgent";
    const row = await insertRequest(ctx, {
      ownerId: owner.id,
      requesterId: ctx.actor.id,
      ...route,
      handoffKey: input.idempotencyKey,
      taskId,
      createdAt: ctx.now.toISOString(),
      handoff: {
        shared: input.shared,
        capability: tag ?? null,
        evidenceNeeded: input.done,
        form: input.form,
        target: address?.handle,
        slot: input.slot,
        key: input.key,
        machine: installation?.machine,
        connectionId: installation?.connectionId,
        // Replies and the outcome go back to the session that asked.
        fromConnectionId: ctx.connectionId,
      },
      question: {
        activity: input.why,
        generatedCopy: { blocker, fallback: "handoffFallback" },
        blocker: t("en", `serverInbox.${blocker}`),
        question: input.need,
        options: [],
        recommended: "",
        reason: "",
        fallback: t("en", "serverInbox.handoffFallback"),
      },
      deadline: due,
    });
    // A card only for an owner who has to decide. An offline target's
    // question waits for it; nobody's Inbox carries it meanwhile.
    if (route && !route.decision) await notifyOwner(ctx, row);
    const related = input.key
      ? await relatedKeyActivity(ctx, [await requestedKey(ctx, input.key)], {
          exceptRequest: row.id,
        })
      : null;
    return {
      ...handedOff(ctx, await deliverWorkTask(ctx, row)),
      ...(related ? { related } : {}),
    };
  },
});

/**
 * A handoff as its requester sees it. While a person decides (the receiving
 * owner approves, or no agent fits and the owner takes it), it carries the
 * card's link and what to do with it, like any request to a person.
 */
function handedOff(ctx: OpContext, row: Request) {
  // A person decides: the target's owner was asked, or no agent took a
  // tagged need and it went to the owner. An offline target is no card.
  const person =
    !row.decision && (row.targetId !== null || !!row.handoff?.ownerNotifiedAt);
  if (person) return asked(ctx, row);
  // Agents take it from the open needs: no person's card to pass on yet.
  const { url: _card, ...shown } = presentation(row, ctx.now, ctx.origin);
  return shown;
}

const claim = defineOp({
  name: "request.claim",
  kind: "write",
  summary: "Take a compatible open need.",
  positional: ["id"],
  input: z.strictObject({ id: recordId }),
  async handler(ctx, { id }) {
    const owner = await requestOwner(ctx);
    const row = await requestById(ctx, id, true);
    if (
      row.targetId === ctx.actor.id &&
      row.handoff &&
      state(row, ctx.now) === "pending"
    ) {
      if ((await handoffRole(ctx, row)) !== "receiver")
        forbidden(
          row.decision
            ? "This handoff is for another session or now needs owner approval."
            : "This handoff is waiting for its owner’s approval.",
        );
      const [requester] = await ctx.db
        .select({ handle: actor.handle })
        .from(actor)
        .where(eq(actor.id, row.requesterId));
      return {
        ...presentation(row, ctx.now, ctx.origin),
        from: requester?.handle,
      };
    }
    const [available] = await ctx.db
      .select({ id: request.id })
      .from(request)
      .where(and(eq(request.id, id), claimableNeeds(ctx)));
    if (!available || !row.handoff)
      conflict("This need is no longer available to you.");
    const [requestingOwner] =
      row.ownerId === owner.id
        ? [owner]
        : await ctx.db
            .select()
            .from(actor)
            .where(and(eq(actor.id, row.ownerId), isNull(actor.disabledAt)));
    const route = await handoffRoute(
      ctx,
      found(requestingOwner, "Active requesting owner"),
      ctx.actor,
      row.handoff.capability,
      row.handoff.shared && row.handoff.form === "text",
      row.handoff.form === "question",
    );
    let handoff = row.handoff;
    if (handoff.workTaskId) {
      const existing = await ctx.db.query.task.findFirst({
        where: eq(task.id, handoff.workTaskId),
      });
      if (
        !existing ||
        existing.assigneeId !== ctx.actor.id ||
        existing.status === "trash"
      ) {
        if (existing && existing.status !== "trash") {
          const { transition } = await import("./tasks.ts");
          await transition(ctx, existing, "trash");
        }
        handoff = {
          ...handoff,
          workTaskId: undefined,
          workTaskNumber: undefined,
        };
      }
    }
    const claimed = await deliverWorkTask(
      ctx,
      await ctx.audit.update("request", row, {
        ...route,
        handoff,
        question: {
          ...questionWithCopy(row, { blocker: "handoffAgentCanTakeOver" }),
          blocker: t("en", "serverInbox.handoffAgentCanTakeOver"),
        },
      }),
    );
    if (!route.decision) await notifyOwner(ctx, claimed, true);
    else await clearInbox(ctx, id);
    const [requester] = await ctx.db
      .select({ handle: actor.handle })
      .from(actor)
      .where(eq(actor.id, row.requesterId));
    // Read back like every other read: the receiver check, not the route.
    return (await handoffRole(ctx, claimed)) === "receiver"
      ? {
          ...presentation(claimed, ctx.now, ctx.origin),
          from: requester?.handle,
        }
      : pendingNeed(claimed, requester?.handle, false);
  },
});

const decide = defineOp({
  name: "request.decide",
  kind: "write",
  summary: "As owner, allow or deny a handoff.",
  positional: ["id", "decision"],
  input: z.strictObject({
    id: recordId,
    decision: z.enum(["once", "always", "deny"]),
  }),
  async handler(ctx, { id, decision }) {
    await reviewExpiredReleases(ctx, eq(request.id, id));
    const row = await requestById(ctx, id, true);
    if (
      ctx.actor.kind !== "human" ||
      (row.reviewerId ?? row.ownerId) !== ctx.actor.id
    )
      forbidden("Only the receiving agent’s owner can decide this handoff.");
    if (
      !row.handoff ||
      !row.targetId ||
      state(row, ctx.now) !== "pending" ||
      row.decision
    )
      conflict("This handoff is no longer waiting for approval.");
    let destination:
      | Awaited<ReturnType<typeof resolveInstallation>>
      | undefined;
    if (decision !== "deny") {
      const [target] = await ctx.db
        .select()
        .from(actor)
        .where(
          and(
            eq(actor.id, row.targetId),
            eq(actor.ownerId, ctx.actor.id),
            routable(ctx),
          ),
        );
      if (!target) conflict("The selected agent is unavailable.");
      if (row.handoff.machine && row.handoff.connectionId)
        destination = await resolveInstallation(
          ctx,
          target,
          row.handoff.machine,
        );
      if (decision === "always") {
        if (
          !mayStand(needOf(row), row.ownerId !== ctx.actor.id) ||
          ownerPreset(ctx.actor) === "approval"
        )
          validation("This handoff takes a one-time decision.");
        const tag = row.handoff.capability;
        const profile = target.capabilityProfile;
        if (!tag || !profile?.tags.includes(tag))
          validation(
            "Standing approval requires an exact tag on this agent's profile.",
          );
        if (row.ownerId !== ctx.actor.id) {
          const shared = profile.shared ?? [];
          if (
            shared.length >= 64 &&
            !shared.some(
              (entry) => entry.ownerId === row.ownerId && entry.tag === tag,
            )
          )
            validation("Remove an unused grant before adding another.");
          await ctx.audit.update("actor", target, {
            capabilityProfile: {
              ...profile,
              shared: [
                ...shared.filter(
                  (entry) => entry.ownerId !== row.ownerId || entry.tag !== tag,
                ),
                { ownerId: row.ownerId, tag, expiresAt: grantExpiry(ctx) },
              ],
            },
          });
        } else {
          await ctx.audit.update("actor", target, {
            capabilityProfile: {
              ...profile,
              allowed: [...new Set([...profile.allowed, tag])],
              allowedUntil: {
                ...profile.allowedUntil,
                [tag]: grantExpiry(ctx),
              },
            },
          });
        }
      }
    }
    const result = await ctx.audit.update("request", row, {
      ...(destination && {
        handoff: { ...row.handoff, ...destination },
        question: {
          ...questionWithCopy(row, { blocker: "handoffAgentCanTakeOver" }),
          blocker: t("en", "serverInbox.handoffAgentCanTakeOver"),
        },
      }),
      decision:
        decision === "deny"
          ? "denied"
          : decision === "always"
            ? "standing"
            : "once",
      decidedAt: ctx.now.toISOString(),
      ...(decision === "deny"
        ? {
            answer: t("en", "serverInbox.handoffDenied"),
            question: questionWithCopy(row, { answer: "handoffDenied" }),
            answeredAt: ctx.now.toISOString(),
          }
        : {}),
    });
    await clearInbox(ctx, id);
    return presentation(
      await deliverWorkTask(ctx, result),
      ctx.now,
      ctx.origin,
    );
  },
});

export async function routeWorkerNeeds(ctx: RunContext) {
  await reviewExpiredReleases(ctx, eq(request.targetId, ctx.actor.id));
  const pending = await ctx.db
    .select()
    .from(request)
    .where(
      and(
        eq(request.targetId, ctx.actor.id),
        inArray(request.decision, releasedRequestDecisions),
        authorizedRelease(ctx.now, request.id),
        unanswered,
        gt(request.deadline, ctx.now.toISOString()),
        sql`${request.handoff}->>'workTaskId' is null`,
      ),
    )
    .limit(20);
  for (const row of pending) await deliverWorkTask(ctx, row);
  const open = await ctx.db
    .select({ id: request.id })
    .from(request)
    .where(
      and(
        claimableNeeds(ctx),
        requestTaskVisibility(ctx, request.taskId),
        // A question waits for a session that can answer it, not a worker.
        sql`${request.handoff}->>'form' <> 'question'`,
      ),
    )
    .limit(10);
  for (const row of open) await claim.handler(ctx, row);
}

type HandoffReturnReason =
  | string
  | { key: "serverInbox.handoffPrivateChannel" };

async function returnHandoffWithReason(
  ctx: RunContext,
  id: string,
  reason: HandoffReturnReason,
) {
  const row = await requestById(ctx, id, true);
  if (
    !row.handoff ||
    row.targetId !== ctx.actor.id ||
    !releasedRequestDecisions.some((value) => value === row.decision)
  )
    forbidden("Only the released recipient can return this handoff.");
  if (state(row, ctx.now) !== "pending") conflict("This handoff is closed.");
  const answer =
    typeof reason === "string" ? requestText(reason) : t("en", reason.key);
  const blocker = t("en", "serverInbox.handoffReturned", { reason: answer });
  const returned = await ctx.audit.update("request", row, {
    answer,
    answeredAt: ctx.now.toISOString(),
    handoff: {
      ...row.handoff,
      returnedAt: ctx.now.toISOString(),
      ownerNotifiedAt: ctx.now.toISOString(),
      returnedBy: [...(row.handoff.returnedBy ?? []), ctx.actor.id],
      returnedFrom: { targetId: row.targetId, reviewerId: row.reviewerId },
    },
    // The release ends in releaseAtEnd (a return always ends it).
    targetId: null,
    reviewerId: null,
    routedAt: null,
    decidedAt: null,
    autonomy: null,
    question: {
      ...questionWithCopy(row, {
        blocker: "handoffReturned",
        answer:
          typeof reason === "string" ? undefined : "handoffPrivateChannel",
      }),
      blocker,
    },
  });
  await taskReceipt(ctx, row, "returned");
  await notifyOwner(ctx, returned, true);
  return presentation(returned, ctx.now, ctx.origin);
}

const returnHandoff = defineOp({
  name: "request.return",
  kind: "write",
  summary: "Return a routed handoff with a reason.",
  positional: ["id", "reason"],
  input: z.strictObject({
    id: recordId,
    reason: line(fieldLimits.requestReturnReason, "Why you return it."),
  }),
  async handler(ctx, { id, reason }) {
    const row = await requestById(ctx, id, true);
    if (!tookOverHandoff(ctx, row)) await assertHandoffRelease(ctx, row);
    return returnHandoffWithReason(ctx, id, reason);
  },
});

const deliver = defineOp({
  name: "request.deliver",
  kind: "write",
  summary: "Return the handoff outcome.",
  positional: ["id"],
  input: z.strictObject({
    id: recordId,
    result: handoffAnswer(),
    evidence: line(240),
    credential: credentialValue.optional(),
  }),
  async handler(ctx, { id, result, evidence, credential }) {
    const row = await requestById(ctx, id, true);
    if (
      row.targetId !== ctx.actor.id ||
      !row.decision ||
      row.decision === "denied" ||
      !row.handoff
    )
      forbidden("Only the approved recipient can deliver this handoff.");
    if (row.handoff.form === "question")
      validation("Settle a question with request.answer and final: true.");
    if (state(row, ctx.now) !== "pending")
      conflict("This handoff is closed or has expired.");
    if (!tookOverHandoff(ctx, row)) await assertHandoffRelease(ctx, row);
    if ((row.handoff.form === "credential") !== !!credential)
      validation(
        "Deliver the requested form. Use the private credential field for credentials.",
      );
    if (
      credential &&
      (result.includes(credential) || evidence.includes(credential))
    )
      validation("Keep the credential out of the result and evidence.");
    requestText(result);
    requestText(evidence);
    const secretRef = credential
      ? await deliverCredential(ctx, row, credential)
      : null;
    const completed = await ctx.audit.update("request", row, {
      answer: result,
      evidence,
      secretRef,
      answeredAt: ctx.now.toISOString(),
    });
    await taskReceipt(ctx, row, credential ? "secret" : "done");
    await clearInbox(ctx, id);
    return presentation(completed, ctx.now, ctx.origin);
  },
});

async function taskHandoffRun(ctx: RunContext, taskId: string) {
  // Match by agent and task across installations so a worker using a different
  // credential cannot publish hand-over text to the shared task. A run is live
  // while running with an unexpired lease and no end time, including a pending
  // cancellation. Suspended, completed, cancelled and replaced runs stop routing.
  if (ctx.actor.kind !== "agent") return {};
  const run = await ctx.db.query.agentRun.findFirst({
    where: and(
      eq(agentRun.taskId, taskId),
      eq(agentRun.agentId, ctx.actor.id),
      eq(agentRun.state, "running"),
      isNull(agentRun.endedAt),
      gt(agentRun.leaseUntil, ctx.now.toISOString()),
    ),
  });
  if (!run) return {};
  return { run, id: await runHandoffId(ctx, run) };
}

/** Write an active hand-over run's task text to its request and return safe task copy. */
export async function recordTaskRunText(
  ctx: RunContext,
  taskId: string,
  text: string,
  { blocked = false, stand }: { blocked?: boolean; stand?: StandNotes } = {},
) {
  const { run, id } = await taskHandoffRun(ctx, taskId);
  if (!run || !id) return { runId: run?.id ?? null };
  const recordedPrivately = await recordPrivateRunText(
    ctx,
    run,
    id,
    text,
    stand,
  );
  const language = await resolvedWorkspaceLanguage(ctx.db);
  return {
    runId: run.id,
    language,
    recordedPrivately,
    status: t(
      language,
      blocked
        ? "serverErrors.runHandoffBlocked"
        : "serverErrors.runHandoffStandDone",
      { id },
    ),
  };
}

async function recordPrivateRunText(
  ctx: RunContext,
  run: typeof agentRun.$inferSelect,
  id: string,
  text: string,
  stand?: StandNotes,
) {
  const row = await handoffRunRequest(ctx, run, id);
  if (!row?.handoff || !row.decision || row.decision === "denied")
    conflict("This hand-over no longer accepts run updates.");
  await appendHandoffRunText(ctx, row, text, { stand, runId: run.id });
  // Keep the private thread event separate from the task's public status event.
  await ctx.audit.flush("Recorded a hand-over work update.");
  return {
    requestId: id,
    message: "Text recorded privately on the hand-over request.",
  };
}

async function appendHandoffRunText(
  ctx: RunContext,
  row: Request,
  value: string,
  {
    wakeAsker = false,
    stand,
    runId,
  }: { wakeAsker?: boolean; stand?: StandNotes; runId?: string } = {},
) {
  const handoff = found(row.handoff ?? undefined, "Hand-over");
  const text = requestText(value);
  await ctx.audit.update("request", row, {
    handoff: {
      ...handoff,
      thread: [
        ...(handoff.thread ?? []),
        {
          by: ctx.actor.handle,
          actorId: ctx.actor.id,
          at: ctx.now.toISOString(),
          text,
          ...(stand ? { stand } : {}),
          ...(runId ? { runId } : {}),
          ...(ctx.actor.kind === "human"
            ? { side: "owner", person: true }
            : { side: "receiver" }),
        },
      ],
    },
  });
  if (!wakeAsker) return;
  await queueSignal(ctx.db, {
    agentId: row.requesterId,
    taskId: row.taskId,
    requestId: row.id,
    actorId: ctx.actor.id,
    kind: "request_follow_up",
    message: text,
    connectionId: handoff.fromConnectionId ?? null,
    at: ctx.now.toISOString(),
  });
  const askingRun =
    row.runId &&
    (await ctx.db.query.agentRun.findFirst({
      where: eq(agentRun.id, row.runId),
    }));
  if (askingRun) await wakeTaskSession(ctx.db, askingRun, ctx.now);
}

/**
 * The run's dispatch scope and current work link were checked by run.finish.
 * A cancellation ends that release for new actions, but the same run can
 * still put its follow-ups on the request as it finishes.
 */
export async function finishHandoffWork(
  ctx: RunContext,
  row: Request,
  bullets: string[],
  evidence: string,
  workTaskId: string | null,
  {
    completed = true,
    followUps = [],
  }: {
    completed?: boolean;
    followUps?: string[];
  } = {},
) {
  if (!row.handoff || !row.decision || row.decision === "denied") return false;
  const credential = row.handoff.form === "credential";
  if (followUps.length)
    await appendHandoffRunText(
      ctx,
      row,
      followUps.map((text) => `Follow-up: ${text}`).join("\n"),
      { wakeAsker: true },
    );
  if (!completed) return false;
  if (row.answeredAt) {
    await taskReceipt(ctx, row, credential ? "secret" : "done", workTaskId);
    return true;
  }
  if (credential) {
    await returnHandoffWithReason(ctx, row.id, {
      key: "serverInbox.handoffPrivateChannel",
    });
    await taskReceipt(ctx, row, "returned", workTaskId);
    return true;
  }
  await deliver.handler(ctx, {
    id: row.id,
    result: (bullets[0] ?? evidence).slice(0, fieldLimits.handoffAnswer),
    evidence: evidence.slice(0, 240),
  });
  await taskReceipt(ctx, row, "done", workTaskId);
  return true;
}

/** The receiver acts only while released, and only in its addressed session. */
async function assertHandoffRelease(ctx: RunContext, row: Request) {
  if ((await handoffRole(ctx, row)) !== "receiver")
    forbidden(
      "This handoff now needs owner approval, or it is for another session.",
    );
}

async function deliverCredential(ctx: RunContext, row: Request, value: string) {
  if (!row.handoff?.slot) return sealCredential(ctx, row, value);
  assertPrivateCredentialInput(ctx);
  const slot = requestSlot(row.handoff.slot);
  try {
    await slot.write(
      { db: ctx.db, ownerId: row.ownerId, requestId: row.id },
      value,
    );
  } catch {
    conflict("The credential destination could not save this delivery.");
  }
  return null;
}

function withdrawalState(row: Request, now: Date) {
  if (row.question.withdrawal) return "withdrawn";
  if (row.closedAt) return "closed";
  if (row.stoppedAt) return "stopped";
  if (row.handoff?.returnedAt) return "returned";
  if (row.decision === "denied") return "denied";
  if (row.answeredAt && row.handoff) return "delivered";
  return state(row, now);
}

async function withdraw(ctx: RunContext, row: Request, reason: string) {
  const asker = await ctx.db.query.actor.findFirst({
    where: eq(actor.id, row.requesterId),
  });
  if (
    row.requesterId !== ctx.actor.id &&
    !(asker?.kind === "agent" && asker.ownerId === ctx.actor.id)
  )
    forbidden(
      "Only the asker or the owner of the asking agent can withdraw this request.",
    );
  const terminal = withdrawalState(row, ctx.now);
  if (terminal !== "pending")
    conflict(
      `This request is ${terminal}. Read its outcome with request.list or create a new request.`,
    );
  // A key request is the asker's to take back like any question: every
  // card of it stops and none of its keys can be approved afterwards.
  const keyBatch =
    row.approval?.resource === "key-review"
      ? row.approval.review?.batch
      : undefined;
  if (
    !keyBatch &&
    (row.action || row.approval || row.prompt || row.recoveryRunId)
  )
    conflict(
      "This workflow is waiting for its own decision. Open its Inbox card.",
    );
  const withdrawal = {
    actorId: ctx.actor.id,
    by: ctx.actor.handle,
    reason: requestText(reason),
  };
  if (row.handoff?.workTaskId) {
    const work = await ctx.db.query.task.findFirst({
      where: eq(task.id, row.handoff.workTaskId),
    });
    const started = await ctx.db.query.agentRun.findFirst({
      where: and(
        eq(agentRun.taskId, row.handoff.workTaskId),
        isNotNull(agentRun.firstLaunchedAt),
      ),
      columns: { id: true },
    });
    if (
      started ||
      work?.assignmentTakenAt ||
      row.handoff.recoveredRunId ||
      work?.status === "doing" ||
      work?.status === "review" ||
      work?.status === "done"
    )
      conflict(
        "This handoff is already in progress. Let the recipient finish or ask an involved owner to stop it explicitly.",
      );
    if (work && work.status !== "trash") {
      const { transition } = await import("./tasks.ts");
      await transition(ctx, work, "trash");
    }
  }
  const changed = await ctx.audit.update("request", row, {
    stoppedAt: ctx.now.toISOString(),
    question: { ...row.question, withdrawal },
  });
  if (!row.question.handoffRequestId) await taskReceipt(ctx, row, "withdrawn");
  if (isQuestion(row)) await clearInbox(ctx, row.id);
  else await notifyOwner(ctx, changed, true);
  if (keyBatch) {
    await withdrawKeyBatch(ctx, keyBatch, withdrawal.reason);
    for (const other of await keyCards(ctx, keyBatch)) {
      if (other.id === row.id) continue;
      const done = await ctx.audit.update("request", other, {
        stoppedAt: ctx.now.toISOString(),
        question: { ...other.question, withdrawal },
      });
      await notifyOwner(ctx, done, true);
    }
  }
  return presentation(changed, ctx.now, ctx.origin);
}

/** The cards of one key request that still wait for a decision. */
async function keyCards(ctx: RunContext, batch: string) {
  return ctx.db
    .select()
    .from(request)
    .where(and(sql`${keyBatchRef} = ${batch}`, unanswered))
    .orderBy(request.createdAt);
}

const stop = defineOp({
  name: "request.stop",
  kind: "write",
  summary:
    "Withdraw with a reason or end your key grants; owners need no reason.",
  positional: ["id"],
  input: z.strictObject({
    id: recordId,
    reason: line(
      fieldLimits.requestStopReason,
      "Why it is no longer needed.",
    ).optional(),
  }),
  async handler(ctx, { id, reason }) {
    // A key request is known to its asker by its own id (key.request,
    // key.status); withdrawing it means withdrawing its open card.
    const keys = await keyBatchOf(ctx, id);
    if (keys) {
      if (!(await isAreaOn(ctx.db, "keys"))) throw areaDisabled("keys");
      const { batch } = keys;
      if (keys.withdrawn)
        conflict("This key request was withdrawn. Ask again if you need keys.");
      const [card] = (await keyCards(ctx, batch)).filter(
        (row) => withdrawalState(row, ctx.now) === "pending",
      );
      if (card) {
        if (!reason)
          validation("Provide a short reason to withdraw the request.");
        return withdraw(ctx, await requestById(ctx, card.id), reason);
      }
      if (ctx.actor.kind === "agent") return endOwnKeyBatch(ctx, batch);
      conflict(
        "This key request is decided. Use key.leases for the grant ID, then key.end.",
      );
    }
    const row = await requestById(ctx, id);
    if (reason) return withdraw(ctx, row, reason);
    if (!row.handoff || ctx.actor.id === row.requesterId)
      validation("Provide a short reason to withdraw the request.");
    if (
      ctx.actor.kind !== "human" ||
      ![row.ownerId, row.reviewerId].includes(ctx.actor.id)
    )
      forbidden("Only the involved owners can stop a handoff.");
    if (row.stoppedAt || (row.handoff.returnedAt && !row.targetId))
      return presentation(row, ctx.now, ctx.origin);
    if (row.secretRef)
      await revokeSecret.handler(ctx, { ref: `secret://${row.secretRef}` });
    if (
      row.handoff.slot &&
      row.answeredAt &&
      row.decision !== "denied" &&
      !row.closedAt
    ) {
      const slot = requestSlot(row.handoff.slot);
      try {
        await slot.revoke({
          db: ctx.db,
          ownerId: row.ownerId,
          requestId: row.id,
        });
      } catch {
        conflict("The credential destination could not revoke this delivery.");
      }
    }
    const now = ctx.now.toISOString();
    const stopped = await ctx.audit.update("request", row, {
      stoppedAt: now,
      answeredAt: row.answeredAt ?? now,
      answer: row.answeredAt
        ? row.answer
        : t("en", "serverInbox.handoffStopped"),
      question: row.answeredAt
        ? undefined
        : questionWithCopy(row, { answer: "handoffStopped" }),
      acknowledged: null,
    });
    await clearInbox(ctx, id);
    return presentation(stopped, ctx.now, ctx.origin);
  },
});

const setAutonomy = defineOp({
  name: "agent.autonomy",
  mcp: "code-only",
  kind: "write",
  summary:
    "Set the default for your own agents (approval gates tasks, Stand/notes edits and merges; additive wiki facts stay allowed).",
  positional: ["preset"],
  input: z.strictObject({
    preset: autonomyPreset.describe(
      "self: act freely; safe: ask before money or deletion; approval: ask before tasks, Stand/notes edits and merges (additive doc.remember facts stay allowed).",
    ),
  }),
  async handler(ctx, { preset }) {
    if (ctx.actor.kind !== "human")
      forbidden("Only a human can set their agents’ autonomy.");
    if (ownerPreset(ctx.actor) !== preset)
      await ctx.audit.update("actor", ctx.actor, { autonomyPreset: preset });
    const pending = await ctx.db
      .select({ row: request, target: actor })
      .from(request)
      .innerJoin(
        actor,
        and(eq(actor.id, request.targetId), eq(actor.ownerId, ctx.actor.id)),
      )
      .where(
        and(
          preset === "approval" ? undefined : eq(request.ownerId, ctx.actor.id),
          isNotNull(request.handoff),
          unanswered,
          gt(request.deadline, ctx.now.toISOString()),
          preset === "approval"
            ? inArray(request.decision, ["preset", "standing"])
            : isNull(request.decision),
        ),
      );
    for (const { row, target } of pending) {
      if (!(await canSeeRequestTask(ctx, row.taskId))) continue;
      if (preset === "approval") {
        const held = await ctx.audit.update("request", row, {
          decision: null,
          decidedAt: null,
          autonomy: null,
          reviewerId: ctx.actor.id,
        });
        await notifyOwner(ctx, held, true);
      } else if (
        !target.disabledAt &&
        (!row.handoff?.capability ||
          target.capabilityProfile?.tags.includes(row.handoff.capability))
      ) {
        await ctx.audit.update(
          "request",
          row,
          await handoffRoute(
            ctx,
            { ...ctx.actor, autonomyPreset: preset },
            target,
            row.handoff?.capability ?? null,
            false,
            row.handoff?.form === "question",
          ),
        );
        await clearInbox(ctx, row.id);
      }
    }
    return { preset };
  },
});

const tagList = z.array(slug).max(8);
export const capabilityProfile = defineOp({
  name: "agent.profile",
  mcp: "code-only",
  kind: "write",
  summary:
    "Set a profile, exact standing handoff tags and who may ask questions, for an agent you own.",
  positional: ["agent"],
  input: z.strictObject({
    agent: actorRef,
    description: line(
      fieldLimits.agentProfile,
      "In your own words, what this agent can reach and do. Omit to keep it.",
    ).optional(),
    tags: tagList.optional().describe("Omit to keep the current tags."),
    questions: z
      .enum(["workspace", "own", "approval"])
      .optional()
      .describe(
        "Who may ask this agent questions without your release each time: any agent of the workspace (default), only your own agents, or nobody (approval).",
      ),
    shared: z
      .array(z.strictObject({ ownerId: recordId, tag: slug }))
      .max(64)
      .optional()
      .describe(
        "Replace grants for requesting human owners and tags. An empty list revokes all.",
      ),
    allowed: tagList
      .optional()
      .describe(
        "Subset of tags that your agents may request without another approval.",
      ),
  }),
  async handler(ctx, input) {
    if (ctx.actor.kind !== "human")
      forbidden("Only a human can manage agent capabilities.");
    const [target] = await ctx.db
      .select()
      .from(actor)
      .where(
        and(
          eq(actor.handle, input.agent),
          eq(actor.ownerId, ctx.actor.id),
          eq(actor.kind, "agent"),
          isNull(actor.disabledAt),
        ),
      );
    const current = found(target, "Owned agent");
    const tags = [...new Set(input.tags ?? current.capabilityProfile?.tags)];
    const questions = input.questions ?? current.capabilityProfile?.questions;
    const allowed = [
      ...new Set(
        input.allowed ??
          current.capabilityProfile?.allowed.filter((tag) =>
            tags.includes(tag),
          ) ??
          [],
      ),
    ];
    if (allowed.some((tag) => !tags.includes(tag)))
      validation(
        "Every standing approval must match a capability tag on this profile.",
      );
    const shared =
      input.shared ??
      current.capabilityProfile?.shared?.filter((entry) =>
        tags.includes(entry.tag),
      );
    if (shared?.length) {
      const owners = await ctx.db
        .select({ id: actor.id })
        .from(actor)
        .where(
          and(
            inArray(
              actor.id,
              shared.map((entry) => entry.ownerId),
            ),
            eq(actor.kind, "human"),
            isNull(actor.disabledAt),
          ),
        );
      if (
        shared.some(
          (entry) =>
            !tags.includes(entry.tag) ||
            entry.ownerId === ctx.actor.id ||
            !owners.some((owner) => owner.id === entry.ownerId),
        )
      )
        validation(
          "Every grant needs another active human owner and a tag on this profile.",
        );
    }
    const profile = {
      ...(shared
        ? {
            shared: input.shared
              ? shared.map((entry) => ({
                  ...entry,
                  expiresAt: grantExpiry(ctx),
                }))
              : shared,
          }
        : {}),
      allowedUntil: Object.fromEntries(
        allowed.map((tag) => [
          tag,
          input.allowed
            ? grantExpiry(ctx)
            : (current.capabilityProfile?.allowedUntil?.[tag] ?? ""),
        ]),
      ),
      description: requestText(
        input.description ?? current.capabilityProfile?.description ?? "",
      ),
      tags,
      allowed,
      ...(questions ? { questions } : {}),
    };
    await ctx.audit.update("actor", current, { capabilityProfile: profile });
    const redirected = await ctx.db
      .select()
      .from(request)
      .where(
        and(
          eq(request.targetId, current.id),
          eq(request.decision, "standing"),
          unanswered,
          gt(request.deadline, ctx.now.toISOString()),
        ),
      );
    for (const row of redirected) {
      if (
        row.handoff?.capability &&
        (row.ownerId === ctx.actor.id
          ? allowed.includes(row.handoff.capability)
          : shared?.some(
              (entry) =>
                entry.ownerId === row.ownerId &&
                entry.tag === row.handoff?.capability,
            ))
      )
        continue;
      await ctx.audit.update("request", row, {
        decision: "denied",
        decidedAt: ctx.now.toISOString(),
        answer: t("en", "serverInbox.standingApprovalRemoved"),
        question: questionWithCopy(row, { answer: "standingApprovalRemoved" }),
        answeredAt: ctx.now.toISOString(),
      });
    }
    return profile;
  },
});

export async function assignedHandoffs(ctx: OpContext) {
  const rows = await ctx.db
    .select({ row: request, from: actor.handle })
    .from(request)
    .innerJoin(actor, eq(actor.id, request.requesterId))
    .where(
      and(
        eq(request.targetId, ctx.actor.id),
        requestTaskVisibility(ctx, request.taskId),
        requestTaskAvailable(request.taskId),
        isRequestReceiver(ctx),
        unanswered,
        gt(request.deadline, ctx.now.toISOString()),
      ),
    )
    .orderBy(desc(request.createdAt))
    .limit(21);
  return rows.map(({ row, from }) => ({
    ...presentation(row, ctx.now, ctx.origin),
    from,
  }));
}

export async function availableHandoffs(ctx: RunContext) {
  const rows = await ctx.db
    .select({ row: request, from: actor.handle })
    .from(request)
    .innerJoin(actor, eq(actor.id, request.requesterId))
    .where(and(claimableNeeds(ctx), requestTaskVisibility(ctx, request.taskId)))
    .orderBy(asc(request.deadline), asc(request.createdAt), asc(request.id))
    .limit(11);
  return Promise.all(
    rows.map(async ({ row, from }) =>
      pendingNeed(row, from, await releasedToMe(ctx, row)),
    ),
  );
}

function deadlineFor(ctx: OpContext, deadline: string) {
  const end = Date.parse(deadline);
  if (end <= +ctx.now || end > +ctx.now + 7 * 86_400_000)
    validation("Set a future deadline within seven days.");
  return new Date(end).toISOString();
}

type HumanPrompt = Pick<
  typeof request.$inferInsert,
  "approval" | "action" | "clarify"
>;
async function createHumanPrompt(
  ctx: RunContext,
  input: {
    title: string;
    activity: NonNullable<RequestCopy["activity"]>;
    where: string;
    fallback: NonNullable<RequestCopy["fallback"]>;
    taskId: string | null;
    deadline: string;
    kind: HumanPrompt;
    handoffRequestId?: string;
  },
) {
  const owner = await requestOwner(ctx);
  await assertRequestTaskVisible(ctx, input.taskId);
  await limitRequests(ctx);
  const row = await insertRequest(ctx, {
    ...input.kind,
    ownerId: owner.id,
    requesterId: ctx.actor.id,
    taskId: input.taskId,
    deadline: deadlineFor(ctx, input.deadline),
    question: {
      question: requestText(input.title),
      handoffRequestId: input.handoffRequestId,
      generatedCopy: { activity: input.activity, fallback: input.fallback },
      activity: requestText(t("en", `serverInbox.${input.activity}`)),
      blocker: requestText(input.where),
      fallback: requestText(t("en", `serverInbox.${input.fallback}`)),
      recommended: "",
      reason: "",
      options: [],
    },
  });
  await notifyOwner(ctx, row);
  return asked(ctx, row);
}

const approval = defineOp({
  name: "request.approval",
  kind: "write",
  summary: "Review exact values.",
  input: z.strictObject({
    payload: approvalPayload,
    task: taskRef.optional(),
    deadline: datetime,
  }),
  async handler(ctx, input) {
    if (
      input.payload.kind === "run-task" &&
      !(await isAreaOn(ctx.db, "runner"))
    )
      throw areaDisabled("runner");
    const frozen = freezeApproval(input.payload);
    if ((await effectiveActionMode(ctx, frozen.payload.kind)) === "never")
      forbidden(
        "Your action policy forbids this step. Ask your owner to review the policy.",
      );
    const linked =
      input.task === undefined ? null : await getTask(ctx, input.task);
    return createHumanPrompt(ctx, {
      title: frozen.payload.target,
      activity: "approvalActivity",
      where: "",
      fallback: "approvalFallback",
      taskId: linked?.id ?? null,
      deadline: input.deadline,
      kind: { approval: frozen },
    });
  },
});

const takeover = defineOp({
  name: "request.takeover",
  kind: "write",
  summary: "Send one action to your owner's Inbox.",
  input: z.strictObject({
    instruction: line(160, "Action and result location (160 chars max)."),
    previousRunId: recordId
      .optional()
      .describe("Retry key for lost-branch recovery."),
    where: line(160, "URL or location (160 chars max)."),
    task: taskRef.optional(),
    deadline: datetime,
  }),
  async handler(ctx, input) {
    const linked =
      input.task === undefined ? null : await getTask(ctx, input.task);
    if (input.previousRunId) {
      if (
        !linked ||
        linked.previousRun?.id !== input.previousRunId ||
        linked.assigneeId !== ctx.actor.id ||
        linked.status !== "todo"
      )
        conflict("This recovery assignment changed.");
      const prior = await ctx.db
        .select()
        .from(request)
        .where(
          and(
            eq(request.taskId, linked.id),
            eq(request.requesterId, ctx.actor.id),
            sql`${request.action}->>'previousRunId' = ${input.previousRunId}`,
          ),
        )
        .limit(1);
      if (prior[0]) return asked(ctx, prior[0]);
    }
    return createHumanPrompt(ctx, {
      title: input.instruction,
      activity: "actionActivity",
      where: input.where,
      fallback: "actionFallback",
      taskId: linked?.id ?? null,
      deadline: input.deadline,
      kind: {
        action: {
          where: requestText(input.where),
          previousRunId: input.previousRunId,
        },
      },
    });
  },
});

const clarify = defineOp({
  name: "request.clarify",
  kind: "write",
  summary: "Bundle up to three ambiguities.",
  input: z.strictObject({
    task: taskRef,
    questions: z
      .array(
        z.strictObject({
          question: questionFields.question,
          options,
          recommended: questionFields.recommended,
        }),
      )
      .min(1)
      .max(3),
    deadline: datetime,
  }),
  async handler(ctx, input) {
    const linked = await getTask(ctx, input.task);
    if (linked.assigneeId !== ctx.actor.id)
      forbidden("Clarify a task assigned to you.");
    const q = input.questions;
    const handoff = await taskHandoffRun(ctx, linked.id);
    const privateAnswers = handoff.id
      ? await ctx.db
          .select({ clarify: request.clarify })
          .from(request)
          .where(
            and(
              sql`${request.question}->>'handoffRequestId' = ${handoff.id}`,
              isNotNull(request.answeredAt),
              isNotNull(request.selections),
            ),
          )
      : [];
    const answered = [
      ...(linked.clarifications ?? []),
      ...privateAnswers.flatMap(({ clarify }) => clarify ?? []),
    ];
    const normalize = (value: string) => value.trim().toLocaleLowerCase("de");
    if (new Set(q.map((item) => normalize(item.question))).size !== q.length)
      validation("Ask each clarification only once.");
    for (const item of q) {
      if (!item.options.includes(item.recommended))
        validation(
          "Set recommended to one exact option for every clarification.",
        );
      for (const text of [item.question, ...item.options]) requestText(text);
      if (
        answered.some(
          (entry) => normalize(entry.question) === normalize(item.question),
        )
      )
        validation(
          "This task already has an answer to that question. Read the Stand and history.",
        );
    }
    const [existing] = await ctx.db
      .select({ id: request.id })
      .from(request)
      .where(
        and(
          eq(request.taskId, linked.id),
          unanswered,
          gt(request.deadline, ctx.now.toISOString()),
          sql`${request.clarify} is not null`,
        ),
      )
      .limit(1);
    if (existing)
      conflict("A clarification card is already open for this task.");
    const filed = await createHumanPrompt(ctx, {
      title: linked.title,
      activity: "clarifyActivity",
      where: "",
      fallback: "clarifyFallback",
      taskId: linked.id,
      deadline: input.deadline,
      kind: { clarify: q },
      handoffRequestId: handoff.id,
    });
    if (!handoff.run || !handoff.id) return filed;
    const recordedPrivately = await recordPrivateRunText(
      ctx,
      handoff.run,
      handoff.id,
      q
        .map(({ question, options }) => [question, ...options].join("\n"))
        .join("\n\n"),
    );
    return { ...filed, recordedPrivately };
  },
});

/** Call this in the dispatch transaction before executing the exact reviewed hub action. */
export async function consumeRequestApproval(
  ctx: RunContext,
  id: string,
  payload: z.output<typeof approvalPayload>,
) {
  const row = await requestById(ctx, id, true);
  const { fingerprint } = freezeApproval(payload);
  if (
    row.requesterId !== ctx.actor.id ||
    row.approval?.resource ||
    !row.approval?.payload ||
    row.approval.fingerprint !== fingerprint
  )
    forbidden("This approval does not cover the requested action.");
  if ((await effectiveActionMode(ctx, payload.kind)) === "never")
    forbidden("Your action policy forbids this step.");
  if (
    row.verdict !== "yes" ||
    row.consumedAt ||
    Date.parse(row.deadline) <= +ctx.now
  )
    conflict(
      "This action needs an unexpired, unused approval with verdict yes.",
    );
  return ctx.audit.update(
    "request",
    row,
    { consumedAt: ctx.now.toISOString() },
    true,
  );
}

/** The caller constructs the payload from actual dispatch inputs inside its write transaction. */
export async function authorizeActionDispatch(
  ctx: RunContext,
  payload: z.output<typeof approvalPayload>,
  { taskId }: { taskId: string | null },
) {
  const mode = await effectiveActionMode(ctx, payload.kind);
  if (mode === "never") forbidden("Your action policy forbids this dispatch.");
  if (mode === "self") return;
  const { fingerprint } = freezeApproval(payload);
  const [approved] = await ctx.db
    .select({ id: request.id })
    .from(request)
    .where(
      and(
        eq(request.requesterId, ctx.actor.id),
        taskId ? eq(request.taskId, taskId) : isNull(request.taskId),
        sql`${request.approval}->>'fingerprint' = ${fingerprint}`,
        eq(request.verdict, "yes"),
        isNull(request.consumedAt),
        isNull(request.closedAt),
        gt(request.deadline, ctx.now.toISOString()),
      ),
    )
    .orderBy(desc(request.createdAt))
    .limit(1);
  if (!approved)
    conflict("This dispatch needs approval for its exact payload.");
  await consumeRequestApproval(ctx, approved.id, payload);
}

const consume = defineOp({
  name: "request.consume",
  kind: "write",
  summary: "Redeem against the exact payload.",
  positional: ["id"],
  input: z.strictObject({ id: recordId, payload: approvalPayload }),
  async handler(ctx, input) {
    if (input.payload.kind === "run-task")
      validation("Run approval is consumed by run.start.");
    const row = await consumeRequestApproval(ctx, input.id, input.payload);
    return { id: row.id, consumedAt: row.consumedAt };
  },
});

export const requestOps = [
  ask,
  answer,
  wait,
  acknowledge,
  list,
  reportPrompt,
  handoff,
  claim,
  decide,
  deliver,
  returnHandoff,
  stop,
  setAutonomy,
  capabilityProfile,
  setActionPolicy,
  approval,
  takeover,
  clarify,
  consume,
] as const;
