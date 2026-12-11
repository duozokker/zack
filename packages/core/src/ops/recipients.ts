import {
  type AnyColumn,
  and,
  eq,
  inArray,
  isNull,
  type SQLWrapper,
  sql,
} from "drizzle-orm";
import { isAreaOn, readAreas } from "../areas.ts";
import type { Db } from "../db/index.ts";
import { visibleRequest } from "../db/record-areas.ts";
import { actor, agentConnection, apiToken, request } from "../db/schema.ts";
import type { Actor, OpContext } from "./define.ts";
import { readyWorker } from "./handoff-work.ts";
import { keyCatalog, personalName, personOf } from "./key-bundles.ts";
import {
  canSeeRequestTask,
  requestParticipant,
  requestTaskVisibility,
} from "./request-access.ts";

/**
 * Who receives what an agent did, and what they may learn from it. Fan-out
 * signals, thread replies, related keys and the agent directory all ask
 * here, per recipient.
 */

const connectionWindowMs = 30 * 60_000;

/**
 * Reachable for routing: a ready worker, or a token or an OAuth connection
 * used in the last 30 minutes.
 */
function recentlyConnected(ctx: Pick<OpContext, "now">, agentId: SQLWrapper) {
  const cutoff = new Date(+ctx.now - connectionWindowMs).toISOString();
  return sql<boolean>`(${readyWorker(ctx, agentId)} or exists (
    select 1 from ${apiToken} where ${apiToken.actorId} = ${agentId}
      and ${apiToken.revokedAt} is null and ${apiToken.lastUsedAt} >= ${cutoff}
  ) or exists (
    select 1 from ${agentConnection} where ${agentConnection.agentId} = ${agentId}
      and ${agentConnection.issuedAt} is not null and ${agentConnection.revokedAt} is null
      and (${agentConnection.expiresAt} is null or ${agentConnection.expiresAt} > ${ctx.now.toISOString()})
      and ${agentConnection.lastUsedAt} >= ${cutoff}
  ))`;
}

/**
 * Rule D, the one active-actor predicate: neither disabled nor removed.
 * Fan-out asks it as is; routing adds a live connection (routable).
 */
/** The actor table or an alias of it. */
type ActorColumns = Record<"id" | "disabledAt" | "removedAt", AnyColumn>;
export const activeActor = (a: ActorColumns = actor) =>
  and(isNull(a.disabledAt), isNull(a.removedAt));

/** An agent a need can be routed to now: active and recently connected. */
export const routable = (
  ctx: Pick<OpContext, "now">,
  a: ActorColumns = actor,
) => and(activeActor(a), recentlyConnected(ctx, a.id));

/** The active recipient of a signal, or nothing. */
export async function activeRecipient(db: Db, id: string) {
  const [row] = await db
    .select()
    .from(actor)
    .where(and(eq(actor.id, id), activeActor()));
  return row;
}

/**
 * A key reference as its writer meant it: `personal` is the writer's own
 * collection, a bare NAME names no collection.
 */
export function storedKeyRef(ref: string, writer: string | null) {
  const at = ref.indexOf("/");
  if (at < 0) return { collection: null, name: ref };
  const collection = ref.slice(0, at);
  return {
    collection:
      collection === "personal" && writer ? personalName(writer) : collection,
    name: ref.slice(at + 1),
  };
}

/** The same key as this recipient would name it. */
/** The key a signal stored (`collection/NAME`), as mayLearn reads it. */
export const storedKey = (key: string | null | undefined) =>
  key
    ? { collection: storedKeyRef(key, null).collection, writer: null }
    : undefined;

export function keyRefFor(
  recipient: Actor,
  collection: string | null,
  name: string,
) {
  if (!collection) return name;
  const own = personOf(recipient);
  return own && collection === personalName(own)
    ? `personal/${name}`
    : `${collection}/${name}`;
}

/**
 * May this recipient learn about this key or task? A key needs Keys on and
 * a collection the recipient sees (another person's personal one never; a
 * bare name only from its own person's agents); a task needs task
 * visibility; a run needs Runner on.
 */
export async function mayLearn(
  db: Db,
  recipient: Actor,
  about: {
    key?: { collection: string | null; writer: string | null };
    taskId?: string | null;
    run?: boolean;
  },
) {
  if (about.key) {
    if (!(await isAreaOn(db, "keys"))) return false;
    const own = personOf(recipient);
    const { collection, writer } = about.key;
    const visible =
      collection === null
        ? !!own && own === writer
        : !collection.startsWith("personal-") ||
          (!!own && collection === personalName(own));
    if (!visible) return false;
  }
  if (about.run && !(await isAreaOn(db, "runner"))) return false;
  if (about.taskId)
    return canSeeRequestTask(
      { db, actor: recipient } as OpContext,
      about.taskId,
    );
  return true;
}

export type SignalRow = {
  requestId: string | null;
  taskId: string | null;
  key: string | null;
  connectionId: string | null;
};

/**
 * Rule E: a signal is a pointer. Read back, each one passes the check a
 * direct read of its subject passes now, for this session: its
 * installation, its request (participant, task, area), its key (mayLearn,
 * Keys on) and its task. What fails is dropped. The feed, request.wait
 * follow-ups and the run wake read signals only through here.
 */
export async function readableSignals<T extends SignalRow>(
  ctx: OpContext,
  rows: T[],
) {
  const ids = [
    ...new Set(rows.flatMap((row) => (row.requestId ? [row.requestId] : []))),
  ];
  const readable = new Set(
    ids.length
      ? (
          await ctx.db
            .select({ id: request.id })
            .from(request)
            .where(
              and(
                inArray(request.id, ids),
                requestParticipant(ctx),
                requestTaskVisibility(ctx, request.taskId),
                visibleRequest(await readAreas(ctx.db)),
              ),
            )
        ).map((row) => row.id)
      : [],
  );
  // A key signal points at a stored key: it must still be in the catalogue
  // key.get reads for this reader (not erased, collection visible).
  const catalog = rows.some((row) => row.key) ? await keyCatalog(ctx) : [];
  const stored = (key: string | null) => {
    if (!key) return true;
    const { collection, name } = storedKeyRef(key, null);
    return catalog.some(
      (b) => b.name === collection && b.variables.includes(name),
    );
  };
  const kept: T[] = [];
  for (const row of rows)
    if (
      (!row.connectionId || row.connectionId === ctx.connectionId) &&
      (!row.requestId || readable.has(row.requestId)) &&
      stored(row.key) &&
      (await mayLearn(ctx.db, ctx.actor, {
        key: storedKey(row.key),
        taskId: row.taskId,
      }))
    )
      kept.push(row);
  return kept;
}
