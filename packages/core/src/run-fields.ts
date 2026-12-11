import { and, eq, inArray, isNull, or, sql } from "drizzle-orm";
import * as s from "./db/schema.ts";
import type { OpContext } from "./ops/define.ts";
import { workTaskId } from "./ops/handoff-work.ts";
import {
  requestParticipant,
  requestTaskVisibility,
} from "./ops/request-access.ts";

/**
 * A run's pointers into requests and signals. They stay on the server:
 * run operations and history leave them out, and run.continue hands out
 * only the answer it checked (resumeReadable).
 */
export const internalRunFields = [
  "resumeAnswer",
  "waitingRequestId",
  "resumeSignalCursor",
  "listenAfter",
  "connectionId",
] as const;

type Internal = (typeof internalRunFields)[number];
export type PublicRun<T> =
  T extends Partial<Record<Internal, unknown>> ? Omit<T, Internal> : T;

const harnessOutputFields = [
  "finalMessage",
  "outputTail",
  "summary",
  "evidence",
  "branch",
  "url",
  "externalRef",
  "providerRunId",
] as const;

export function publicRun<T>(row: T, outputReadable = true): PublicRun<T> {
  if (!row || typeof row !== "object") return row as PublicRun<T>;
  const rest = { ...row } as Record<string, unknown>;
  for (const field of internalRunFields) delete rest[field];
  if (!outputReadable) {
    for (const field of harnessOutputFields)
      if (field in rest) rest[field] = null;
    if ("hasOutput" in rest) rest.hasOutput = false;
  }
  return rest as PublicRun<T>;
}

type RunAssignment = Pick<
  typeof s.agentRun.$inferSelect,
  "taskId" | "scopeEventId"
>;
type RunIdentity = RunAssignment &
  Pick<typeof s.agentRun.$inferSelect, "agentId">;

function indexLinks(links: { key: string; id: string }[]) {
  const indexed = new Map<string, string[]>();
  for (const { key, id } of links) {
    const ids = indexed.get(key);
    if (ids) ids.push(id);
    else indexed.set(key, [id]);
  }
  return indexed;
}

/** Resolve a page of runs against both the current work tasks and their assignments. */
export async function runHandoffs(
  ctx: Pick<OpContext, "db" | "actor" | "now" | "connectionId">,
  runs: readonly RunAssignment[],
) {
  const taskIds = [...new Set(runs.map((run) => run.taskId))];
  const scopeIds = [...new Set(runs.flatMap((run) => run.scopeEventId ?? []))];
  const assignmentKey = (scope: string | null, task: string) =>
    `${scope}/${task}`;
  const assignedTask = sql<string>`change->'after'->'handoff'->>'workTaskId'`;
  const assignments = scopeIds.length
    ? await ctx.db
        .select({
          scope: sql<string>`${s.event.id}`,
          taskId: assignedTask,
          id: sql<string>`change->>'id'`,
        })
        .from(
          sql`${s.event} cross join lateral jsonb_array_elements(${s.event.changes}) as change`,
        )
        .where(
          and(
            inArray(s.event.id, scopeIds),
            sql`change->>'entity' = 'request'`,
            inArray(assignedTask, taskIds),
          ),
        )
    : [];
  const original = indexLinks(
    assignments.map(({ scope, taskId, id }) => ({
      key: assignmentKey(scope, taskId),
      id,
    })),
  );
  const requests = taskIds.length
    ? await ctx.db
        .select({
          id: s.request.id,
          taskId: workTaskId,
          readable: sql<boolean>`(${requestParticipant(ctx)} and ${requestTaskVisibility(ctx, s.request.taskId)})`,
        })
        .from(s.request)
        .where(
          or(
            inArray(workTaskId, taskIds),
            inArray(s.request.id, [
              ...new Set(assignments.map(({ id }) => id)),
            ]),
          ),
        )
    : [];
  const current = indexLinks(
    requests.flatMap(({ taskId, id }) => (taskId ? [{ key: taskId, id }] : [])),
  );
  const readable = new Set(
    requests.filter((row) => row.readable).map((row) => row.id),
  );

  return (run: RunAssignment) => {
    // The audited assignment survives detachment or deletion of the request.
    const ids = [
      ...(original.get(assignmentKey(run.scopeEventId, run.taskId)) ?? []),
      ...(current.get(run.taskId) ?? []),
    ];
    return {
      requestId: ids.at(0),
      readable: ids.every((id) => readable.has(id)),
    };
  };
}

export async function runHandoffId(ctx: OpContext, run: RunAssignment) {
  return (await runHandoffs(ctx, [run]))(run).requestId;
}

export async function runOutputReaders(
  ctx: OpContext,
  runs: readonly RunIdentity[],
) {
  const handoff = await runHandoffs(
    ctx,
    runs.filter((run) => run.agentId !== ctx.actor.id),
  );
  return (run: RunIdentity) =>
    run.agentId === ctx.actor.id || handoff(run).readable;
}

export async function runForReader<T extends RunIdentity>(
  ctx: OpContext,
  run: T,
): Promise<PublicRun<T>> {
  const mayRead = await runOutputReaders(ctx, [run]);
  return publicRun(run, mayRead(run));
}

export function snapshotRunIdentity(
  row: s.Snapshot | null,
): RunIdentity | undefined {
  if (typeof row?.taskId !== "string" || typeof row.agentId !== "string")
    return;
  return {
    taskId: row.taskId,
    agentId: row.agentId,
    scopeEventId:
      typeof row.scopeEventId === "string" ? row.scopeEventId : null,
  };
}

/**
 * The running run a filing (request, key request) belongs to: this agent's
 * run on the task, started from the caller's session. agent_run.connectionId
 * is the connection that called run.start; the runner and the harness it
 * launches share their installation's credential. Without a connection on
 * either side (a server-side run, a zk_ token) both are null and match.
 * Another installation's filing on the same task belongs to no run.
 */
export function sessionRun(
  ctx: Pick<OpContext, "db" | "actor" | "connectionId">,
  taskId: string,
) {
  return ctx.db.query.agentRun.findFirst({
    where: and(
      eq(s.agentRun.taskId, taskId),
      eq(s.agentRun.agentId, ctx.actor.id),
      eq(s.agentRun.state, "running"),
      ctx.connectionId
        ? eq(s.agentRun.connectionId, ctx.connectionId)
        : isNull(s.agentRun.connectionId),
    ),
  });
}
