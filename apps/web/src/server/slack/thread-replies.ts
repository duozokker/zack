import {
  type Actor,
  callOp,
  type Db,
  deferredTransaction,
  isAreaOn,
  normalizeOpError,
  recordRequestFollowUp,
  requestArea,
  requestText,
  schema,
} from "@zack/core";
import { type AgentModel, classifyRequestReply } from "@zack/core/agent";
import { takenOver } from "@zack/core/inbox-cards";
import { t } from "@zack/i18n";
import { and, eq, like, type SQLWrapper, sql } from "drizzle-orm";
import { alias } from "drizzle-orm/pg-core";
import { withCardLock } from "./actions";
import {
  cardLanguage,
  context,
  isThreadHelp,
  isThreadOutcome,
  threadOutcomeBlock,
} from "./blocks";
import { SlackApiError, slackClient } from "./client";
import type { SlackConfig } from "./config";
import type { Job, Runtime, TurnPayload } from "./conversation";
import { recordSlackReply } from "./health";
import { createUserLookup, slackLanguage } from "./identity";
import { once, postOnce, RetryLater, requireSlackDelivery } from "./outbox";

const notificationKey =
  /^notify:(?:reroute:)?([a-f0-9-]{36})(?::(request-rerouted:[a-f0-9-]+))?$/i;

type ThreadCard = {
  itemId: string;
  revision?: string;
  numberedOptions: boolean;
};

/** Bind the reply to a delivery Zack recorded, using Slack's channel and root ts. */
export async function notificationThread(
  db: Db,
  channel: string,
  root: string,
): Promise<ThreadCard | undefined> {
  const post = schema.slackPost;
  const [delivery] = await db
    .select({ key: post.key, state: schema.slackJob.state })
    .from(post)
    .innerJoin(schema.slackJob, eq(schema.slackJob.id, post.key))
    .where(
      and(
        eq(post.channel, channel),
        eq(post.ts, root),
        like(post.key, "notify:%"),
      ),
    );
  const match = delivery?.key.match(notificationKey);
  if (!match) return;
  const item = await db.query.inboxItem.findFirst({
    where: eq(schema.inboxItem.id, match[1]),
    columns: { requestId: true, kind: true },
  });
  if (
    !item?.requestId &&
    item?.kind !== "approval" &&
    item?.kind !== "answer" &&
    delivery.state?.replyCard !== true
  )
    return;
  return {
    itemId: match[1],
    numberedOptions: delivery.state?.numberedOptions === true,
    revision:
      match[2] ??
      (delivery.key.startsWith("notify:reroute:")
        ? "request-rerouted"
        : undefined),
  };
}

const earlierJob = alias(schema.slackJob, "earlier_card_reply");

/** A lease or backoff does not let a later message pass a queued predecessor. */
export function hasEarlierCardReply(payload: SQLWrapper) {
  return sql`exists (
    select 1 from ${schema.slackJob} as ${sql.identifier("earlier_card_reply")}
    where ${earlierJob.payload} is not null
      and ${earlierJob.payload}->>'cardReply' = 'true'
      and ${earlierJob.payload}->>'team' = (${payload})->>'team'
      and ${earlierJob.payload}->>'channel' = (${payload})->>'channel'
      and ${earlierJob.payload}->>'root' = (${payload})->>'root'
      and (${earlierJob.payload}->>'ts')::numeric < ((${payload})->>'ts')::numeric
  )`;
}

const normalize = (value: string) =>
  value.normalize("NFKC").toLowerCase().trim().replace(/\s+/gu, " ");

/** Legacy task questions take only a whole displayed choice by reply. */
function legacyChoice(text: string, options: string[], numbered: boolean) {
  const exact = options.find((option) => option === text.trim());
  if (exact) return exact;
  const reply = normalize(text);
  const matches = options.filter((option, index) => {
    const label = normalize(option);
    const letter = /^([a-z])[.):]\s/u.exec(label)?.[1];
    const number = String(index + 1);
    return (
      reply === label ||
      (letter !== undefined && (reply === letter || reply === `${letter}.`)) ||
      (numbered &&
        (reply === number ||
          reply === `${number}.` ||
          reply === normalize(`${number}. ${option}`.slice(0, 75))))
    );
  });
  return matches.length === 1 ? matches[0] : undefined;
}

function replyText(payload: TurnPayload) {
  return payload.text.replace(/&(lt|gt|amp);/g, (_match, entity: string) =>
    entity === "lt" ? "<" : entity === "gt" ? ">" : "&",
  );
}

type Receipt =
  | "slackThread.sent"
  | "slackThread.sentLate"
  | "slackThread.followUp"
  | "slackThread.followUpLate"
  | "slackThread.answered"
  | "slackThread.closed"
  | "slackThread.expired"
  | "slackThread.recipient"
  | "slackThread.buttons"
  | "slackThread.inbox"
  | "slackThread.approvalFollowUp"
  | "slackThread.taskApprovalFollowUp"
  | "slackThread.terminal"
  | "slackThread.invalid";

const terminal = new Set<Receipt>([
  "slackThread.sent",
  "slackThread.sentLate",
  "slackThread.answered",
  "slackThread.closed",
  "slackThread.expired",
]);

type Request = typeof schema.request.$inferSelect;
type InboxItem = typeof schema.inboxItem.$inferSelect;

function closedCard(item: InboxItem, card: ThreadCard) {
  return (
    !item.clearedAt &&
    (card.revision || item.action?.startsWith("request-rerouted")) &&
    card.revision !== item.action
  );
}

function requestReplyState(
  row: Request | undefined,
  item: InboxItem,
  actor: Actor,
  now: Date,
): { receipt: Receipt } | { row: Request; late: boolean } {
  if (
    !row ||
    row.stoppedAt ||
    row.closedAt ||
    row.question.withdrawal ||
    (row.handoff?.returnedAt && !row.targetId)
  )
    return { receipt: "slackThread.closed" };
  if (row.answeredAt) return { receipt: "slackThread.answered" };
  const late = !!row.fallbackAt || Date.parse(row.deadline) <= +now;
  if (
    late &&
    (row.approval ||
      (row.handoff &&
        (row.targetId ||
          row.handoff.slot ||
          row.handoff.form === "credential")) ||
      row.prompt?.interactive ||
      row.recoveryRunId)
  )
    return { receipt: "slackThread.expired" };
  if (item.clearedAt) return { receipt: "slackThread.closed" };
  if (row.approval) return { row, late };
  if (row.handoff?.form === "credential" || row.handoff?.slot)
    return { receipt: "slackThread.inbox" };
  if (
    row.handoff &&
    row.targetId &&
    !(row.targetId === actor.id && takenOver(row))
  )
    return { receipt: "slackThread.buttons" };
  if (row.prompt && !row.prompt.interactive)
    return { receipt: "slackThread.terminal" };
  if (row.action || row.recoveryRunId)
    return { receipt: "slackThread.buttons" };
  return { row, late };
}

export async function handleThreadReply(
  runtime: Runtime,
  config: SlackConfig,
  job: Job,
  payload: TurnPayload,
  card: ThreadCard,
  model: AgentModel | undefined,
) {
  const { db } = runtime;
  await requireSlackDelivery(db);
  const client = slackClient(config);
  const { actor } = await createUserLookup(
    db,
    client,
    config,
    payload.team,
  )(payload.user);
  // The reply's sender: their language, else the workspace's.
  const language = await slackLanguage(db, actor);
  const text = replyText(payload);
  const stored = job.state?.threadReceipt as Receipt | undefined;
  async function classify() {
    if (stored || !actor || !text.trim()) return;
    const item = await db.query.inboxItem.findFirst({
      where: eq(schema.inboxItem.id, card.itemId),
    });
    if (!item?.requestId || item.actorId !== actor.id || closedCard(item, card))
      return;
    const row = await db.query.request.findFirst({
      where: eq(schema.request.id, item.requestId),
    });
    if (
      "receipt" in requestReplyState(row, item, actor, new Date()) ||
      !row ||
      row.approval
    )
      return;
    try {
      requestText(text);
    } catch {
      return;
    }
    const area = requestArea(row);
    if (area && !(await isAreaOn(db, area))) return;
    const { question, options, recommended } = row.question;
    return {
      id: row.id,
      decision: await classifyRequestReply(model, {
        question,
        options,
        recommended,
        clarifications: row.clarify,
        reply: text,
      }),
    };
  }
  const classified = await classify();

  // Classification cannot hold the domain write lock. Validate the current
  // card again under that lock and persist the result alongside the answer.
  const receipt =
    stored ??
    (await deferredTransaction(db, async (tx, deferred) => {
      const result = await (async (): Promise<Receipt> => {
        await requireSlackDelivery(tx);
        // An older event may have arrived while this reply was being classified.
        const [order] = await tx
          .select({
            earlier: hasEarlierCardReply(
              sql`${JSON.stringify(payload)}::jsonb`,
            ),
          })
          .from(schema.slackJob)
          .where(eq(schema.slackJob.id, job.id));
        if (order?.earlier) throw new RetryLater(1);
        const item = await tx.query.inboxItem.findFirst({
          where: eq(schema.inboxItem.id, card.itemId),
        });
        if (!item) return "slackThread.closed";
        if (!actor || item.actorId !== actor.id) return "slackThread.recipient";
        const current = await tx.query.actor.findFirst({
          where: eq(schema.actor.id, actor.id),
        });
        if (!current || current.disabledAt) return "slackThread.recipient";
        if (closedCard(item, card)) return "slackThread.closed";
        const ctx = {
          ...runtime,
          db: tx,
          deferred,
          actor: current,
          via: "slack" as const,
          now: new Date(),
        };
        try {
          if (!item.requestId) {
            if (item.kind === "answer" && item.taskId) {
              const task = await tx.query.task.findFirst({
                where: eq(schema.task.id, item.taskId),
              });
              if (!task || task.status === "trash") return "slackThread.closed";
              if (task.answer) return "slackThread.answered";
              if (item.clearedAt) return "slackThread.closed";
              const pick = legacyChoice(
                text,
                task.options ?? [],
                card.numberedOptions,
              );
              if (!pick) return "slackThread.buttons";
              await callOp(ctx, "task.answer", {
                id: task.num,
                ...(task.multiple ? { selections: [pick] } : { answer: pick }),
              });
              return "slackThread.sent";
            }
            if (item.kind === "approval" && item.taskId && !item.clearedAt) {
              await callOp(ctx, "comment.add", {
                id: item.taskId,
                text: requestText(text),
              });
              return "slackThread.taskApprovalFollowUp";
            }
            return "slackThread.closed";
          }
          const row = await tx.query.request.findFirst({
            where: eq(schema.request.id, item.requestId),
          });
          const state = requestReplyState(row, item, current, ctx.now);
          if ("receipt" in state) return state.receipt;
          const { row: request, late } = state;
          requestText(text);
          if (request.approval) {
            await recordRequestFollowUp(ctx, request.id, text);
            return "slackThread.approvalFollowUp";
          }
          const decision =
            classified?.id === request.id ? classified.decision : undefined;
          if (
            decision?.kind === "answer" &&
            text.trim() &&
            !request.clarify &&
            !request.question.multiple
          ) {
            try {
              await callOp(
                { ...ctx, slackAnswerText: text },
                "request.answer",
                { id: request.id },
              );
              return late ? "slackThread.sentLate" : "slackThread.sent";
            } catch (error) {
              if (normalizeOpError(error).code !== "validation") throw error;
            }
          }
          // Unrelated comments and an uncertain or unavailable classifier
          // still deliver the verified person's exact words to the asker.
          await recordRequestFollowUp(ctx, request.id, text);
          return late ? "slackThread.followUpLate" : "slackThread.followUp";
        } catch (error) {
          const failure = normalizeOpError(error);
          if (failure.code === "internal") throw error;
          if (failure.code === "area_disabled") return "slackThread.inbox";
          if (failure.code === "validation") return "slackThread.invalid";
          if (failure.code === "forbidden") return "slackThread.recipient";
          return "slackThread.closed";
        }
      })();
      await tx
        .update(schema.slackJob)
        .set({
          state: sql`coalesce(${schema.slackJob.state}, '{}'::jsonb) || ${JSON.stringify({ threadReceipt: result })}::jsonb`,
        })
        .where(eq(schema.slackJob.id, job.id));
      return result;
    }));

  const destination = { channel: payload.channel, thread_ts: payload.root };
  const confirmation = { ...destination, text: t(language, receipt) };
  if (receipt === "slackThread.recipient") {
    await once(db, `thread-reply:${job.id}`, payload.channel, () =>
      client.ephemeral({ ...confirmation, user: payload.user }),
    );
  } else {
    await postOnce(db, client, `thread-reply:${job.id}`, confirmation);
    if (terminal.has(receipt)) {
      // A click and a reply share the same card lock. Fetch the latest blocks
      // while holding it so an older click's payload cannot restore controls.
      await withCardLock(db, payload.channel, payload.root, async () => {
        const original = await client.rootMessage(
          payload.channel,
          payload.root,
        );
        if (!original?.blocks) return;
        const language = cardLanguage(original.blocks);
        const line = t(
          language,
          receipt === "slackThread.sent" || receipt === "slackThread.sentLate"
            ? "slackThread.answered"
            : receipt,
        );
        await client
          .update({
            channel: payload.channel,
            ts: payload.root,
            text: original.text ?? line,
            blocks: [
              ...original.blocks.filter(
                (block) =>
                  block.type !== "actions" &&
                  !isThreadHelp(block) &&
                  !isThreadOutcome(block),
              ),
              { ...context(line), block_id: threadOutcomeBlock(language) },
            ],
          })
          .catch((error: unknown) => {
            if (
              !(
                error instanceof SlackApiError &&
                error.code === "message_not_found"
              )
            )
              throw error;
          });
      });
    }
  }
  await recordSlackReply(db, job);
  return true;
}
