import { eq, type SQLWrapper, sql } from "drizzle-orm";
import { agentSignal, event, keyBundle, request, task } from "../db/schema.ts";
import { conflict, forbidden } from "../errors.ts";
import type { OpContext } from "./define.ts";

import { authorizedRelease } from "./handoff-consent.ts";

/**
 * Rule H: what any response or history entry shows of a hand-over's
 * addressing. The target's machine stays (whoever could address it could
 * list it); connection ids are kept for routing signals only. A credential
 * need's structured `key` stays server-side too: it may name the asker's
 * personal collection, which no other person's key.get sees, and no client
 * reads it (key waiters and related keys use it on the server).
 */
export function publicHandoff<T extends Record<string, unknown> | null>(
  handoff: T,
): T {
  if (!handoff) return handoff;
  const { connectionId: _c, fromConnectionId: _f, key: _k, ...rest } = handoff;
  return rest as T;
}

export const keyBatchRef = sql<string>`${request.approval}->'review'->>'batch'`;

export function keyReviewBatch(approval: unknown) {
  const card = approval as typeof request.$inferSelect.approval;
  return card?.resource === "key-review" ? card.review?.batch : undefined;
}

/** Central seam for private-task scope. Every request audience also needs task access. */
export function requestTaskVisibility(
  _ctx: Pick<OpContext, "actor">,
  taskId: SQLWrapper,
) {
  return sql`(${taskId} is null or exists (
    select 1 from ${task} where ${task.id} = ${taskId}
  ))`;
}

export async function canSeeRequestTask(ctx: OpContext, taskId: string | null) {
  if (!taskId) return true;
  const [row] = await ctx.db
    .select({ id: task.id })
    .from(task)
    .where(
      sql`${task.id} = ${taskId} and ${requestTaskVisibility(ctx, sql`${taskId}::uuid`)}`,
    )
    .limit(1);
  return !!row;
}

export async function assertRequestTaskVisible(
  ctx: OpContext,
  taskId: string | null,
) {
  if (!(await canSeeRequestTask(ctx, taskId)))
    forbidden("This request’s task is not available.");
}

export function requestTaskAvailable(taskId: SQLWrapper) {
  return sql`not exists (select 1 from ${task} where ${task.id} = ${taskId} and ${task.status} = 'trash')`;
}

export async function assertRequestTaskAvailable(
  ctx: OpContext,
  taskId: string | null,
) {
  if (!taskId) return;
  const [linked] = await ctx.db
    .select({ status: task.status })
    .from(task)
    .where(eq(task.id, taskId));
  if (linked?.status === "trash")
    conflict("This request’s task is in the trash.");
}

export const releasedRequestDecisions = ["once", "standing", "preset"] as const;

type RequestAudience = Record<
  | "requesterId"
  | "ownerId"
  | "reviewerId"
  | "targetId"
  | "decision"
  | "connectionId"
  | "returnedTargetId"
  | "returnedReviewerId",
  SQLWrapper
>;

const requestAudience: RequestAudience = {
  ...request,
  connectionId: sql`(${request.handoff}->>'connectionId')`,
  returnedTargetId: sql`(${request.handoff}->'returnedFrom'->>'targetId')`,
  returnedReviewerId: sql`(${request.handoff}->'returnedFrom'->>'reviewerId')`,
};

/**
 * The receiver of a hand-over: its target with a released decision. While
 * the request is open the release must be authorized now; once it ended,
 * the stored decision is what was authorized at the end (rule F,
 * releaseAtEnd). For `handle@machine` only that installation's session.
 */
/** Who reads: the caller, when, and from which installation. */
type Reader = Pick<OpContext, "actor" | "now" | "connectionId">;

function requestReceiver(ctx: Reader, audience: RequestAudience) {
  return sql`(${audience.targetId} = ${ctx.actor.id} and ${audience.decision} in
      (${sql.join(
        releasedRequestDecisions.map((value) => sql`${value}`),
        sql`, `,
      )}) and ${audience.targetId === request.targetId ? sql`(${request.answeredAt} is not null or ${request.fallbackAt} is not null or ${request.stoppedAt} is not null or ${request.closedAt} is not null or ${authorizedRelease(ctx.now, request.id)})` : sql`true`}
      and (${audience.connectionId} is null or ${audience.connectionId} = ${ctx.connectionId ?? null}))`;
}

/** requestReceiver for the request table. */
export const isRequestReceiver = (ctx: OpContext) =>
  requestReceiver(ctx, requestAudience);

/**
 * Who may read a request: its asker, its owner or reviewer, and its
 * released receiver (requestReceiver).
 */
export function requestParticipant(
  ctx: Reader,
  audience: RequestAudience = requestAudience,
) {
  const id = ctx.actor.id;
  // A returned hand-over keeps its receiver (that session) and reviewing
  // owner as readers; the return ended the release (releaseAtEnd).
  return sql<boolean>`coalesce((
    ${audience.requesterId} = ${id}
    or ${audience.ownerId} = ${id}
    or ${audience.reviewerId} = ${id}
    or ${requestReceiver(ctx, audience)}
    or ${audience.returnedReviewerId} = ${id}
    or (${audience.returnedTargetId} = ${id} and (${audience.connectionId} is null or ${audience.connectionId} = ${ctx.connectionId ?? null}))
  ), false)`;
}

/**
 * The one answer to "may this caller read this hand-over and act on it,
 * and as which side". request.wait, request.list, request.claim, replies
 * and the signal feed ask it.
 */
export async function handoffRole(
  ctx: OpContext,
  row: typeof request.$inferSelect,
): Promise<"receiver" | "asker" | "owner" | "returned" | null> {
  if (row.targetId === ctx.actor.id) {
    const [hit] = await ctx.db
      .select({ id: request.id })
      .from(request)
      .where(
        sql`${request.id} = ${row.id} and ${requestReceiver(ctx, requestAudience)}`,
      );
    if (hit) return "receiver";
  }
  if (row.requesterId === ctx.actor.id) return "asker";
  if (row.ownerId === ctx.actor.id || row.reviewerId === ctx.actor.id)
    return "owner";
  const from = row.handoff?.returnedFrom;
  if (from?.reviewerId === ctx.actor.id) return "owner";
  // The receiver it was returned from reads it, from its session only.
  if (
    from?.targetId === ctx.actor.id &&
    (!row.handoff?.connectionId ||
      row.handoff.connectionId === ctx.connectionId)
  )
    return "returned";
  return null;
}

/** Closing a wait records a receipt without starting a turn. */
export const closedSignal = (
  now: Date,
) => sql<boolean>`(${agentSignal.kind} in ('settled','withdrawn') or (
    ${agentSignal.kind} = 'task' and exists (
      select 1 from ${event} cross join lateral jsonb_array_elements(${event.changes}) change
      where ${event.id} = ${agentSignal.sourceEventId} and change->>'entity' = 'task'
      and change->>'id' = ${agentSignal.taskId}::text and change->'after'->>'status' = 'trash'
      and change->'before'->>'status' is distinct from 'trash'
    )
  ) or (
    ${agentSignal.kind} in ('outcome','request_follow_up') and exists (
      select 1 from ${request} where ${request.id} = ${agentSignal.requestId} and ${request.stoppedAt} is not null
      and ${request.question}->'withdrawal'->>'actorId' = ${agentSignal.agentId}::text
    )
  ) or (
  ${agentSignal.kind} in ('handoff', 'request_follow_up') and exists (
    select 1 from ${request} where ${request.id} = ${agentSignal.requestId} and ${request.handoff}->>'form' = 'question'
    and (${request.answeredAt} is not null or ${request.stoppedAt} is not null or ${request.fallbackAt} is not null or ${request.deadline} <= ${now.toISOString()})
  )))`;

function snapshotParticipant(ctx: OpContext, snapshot: SQLWrapper) {
  const field = (key: string) => sql`(${snapshot}->>${key})`;
  return requestParticipant(ctx, {
    requesterId: field("requesterId"),
    ownerId: field("ownerId"),
    reviewerId: field("reviewerId"),
    targetId: field("targetId"),
    decision: field("decision"),
    connectionId: sql`(${snapshot}->'handoff'->>'connectionId')`,
    returnedTargetId: sql`(${snapshot}->'handoff'->'returnedFrom'->>'targetId')`,
    returnedReviewerId: sql`(${snapshot}->'handoff'->'returnedFrom'->>'reviewerId')`,
  });
}

/** Keep all request changes in an event within the request's audience. */
export function visibleRequestEvent(
  ctx: OpContext,
  changes: SQLWrapper = event.changes,
) {
  // A personal bundle is its person's (key-bundles.ts visibleBundle): its
  // changes, and its stored versions, are nobody else's history.
  const person =
    (ctx.actor.kind === "human" ? ctx.actor.id : ctx.actor.ownerId) ?? "";
  const othersPersonal = (name: SQLWrapper, owner: SQLWrapper) =>
    sql`((${name}) = ('personal-' || (${owner})) and (${owner}) <> ${person})`;
  return sql<boolean>`not exists (
      select 1
      from jsonb_array_elements(${changes}) as change
      cross join lateral (
        select coalesce(nullif(change->'after', 'null'), change->'before') as row
      ) as snapshot
      left join ${request} on ${request.id} = (
        case when change->>'entity' = 'request' then change->>'id'
          else coalesce(change->'after'->>'requestId', change->'before'->>'requestId') end
      )::uuid
      where case change->>'entity'
        when 'request' then not (
          -- An irreversible removal stores only the ID. It has no snapshot to protect.
          (change->>'after' is null and change->'before' = jsonb_build_object('id', change->>'id'))
          or (${snapshotParticipant(ctx, sql`row`)}
            and (${request.id} is null or ${requestParticipant(ctx)})
            and ${requestTaskVisibility(ctx, sql`coalesce(${request.taskId}, (row->>'taskId')::uuid)`)})
        )
        when 'key_lease' then not coalesce((
          ${ctx.actor.id} in (row->>'requesterId', row->>'personId') or
          ((row->>'vouched')::boolean and exists (
            select 1 from ${keyBundle} where ${keyBundle.id}::text = row->>'bundleId'
            and ${keyBundle.ownerId} = ${ctx.actor.id}
          ))
        ),false)
        when 'key_access' then not coalesce((
          row->>'actorId' = ${ctx.actor.id} or exists (
            select 1 from ${keyBundle} where ${keyBundle.id}::text = row->>'bundleId'
            and ${keyBundle.ownerId} = ${ctx.actor.id}
          )
        ),false)
        when 'key_bundle' then coalesce(${othersPersonal(sql`row->>'name'`, sql`row->>'ownerId'`)}, false)
        when 'key_version' then exists (
          select 1 from ${keyBundle} where ${keyBundle.id}::text = row->>'bundleId'
          and ${othersPersonal(keyBundle.name, sql`${keyBundle.ownerId}::text`)}
        )
        when 'request_secret' then row->>'requestId' is not null and not (
          ${requestParticipant(ctx)} and ${requestTaskVisibility(ctx, request.taskId)}
        )
        when 'inbox_item' then (coalesce(change->'after'->>'requestId', change->'before'->>'requestId') is not null and not (
          ${requestParticipant(ctx)} and ${requestTaskVisibility(ctx, request.taskId)}
        )) or (row->>'kind' = 'key_ended' and row->>'actorId' <> ${person})
        else false
      end
    )`;
}
