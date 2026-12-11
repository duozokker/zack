import { and, desc, eq, gt, inArray, isNull, or, sql } from "drizzle-orm";
import { z } from "zod";
import { listenerMode } from "../access.ts";
import {
  agentConnection,
  agentSignal,
  event,
  harnessSession,
  request,
  sessionSubject,
  sessionWake,
  task,
} from "../db/schema.ts";
import { forbidden } from "../errors.ts";
import type { Audit } from "../events.ts";
import { defineOp, type OpContext } from "./define.ts";
import { readableSignals } from "./recipients.ts";
import { keyReviewBatch, requestTaskVisibility } from "./request-access.ts";
import {
  pendingDispatch,
  receiveSessionSignals,
  recordReceipt,
} from "./session-delivery.ts";
import { connectionWakeStatus, wakeGuidance } from "./wake-status.ts";

const identifier = z.string().regex(/^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$/);
const touch = defineOp({
  name: "session.touch",
  summary: "Report session activity.",
  kind: "write",
  mcp: "code-only",
  input: z.strictObject({
    harness: z.enum([
      "claude-code",
      "codex",
      "gemini",
      "antigravity",
      "cursor",
    ]),
    session: identifier,
    machine: z.string().min(1).max(255),

    thread: z
      .string()
      .regex(/^[A-Za-z0-9][A-Za-z0-9:_-]{0,255}$/)
      .optional(),
    receive: z.enum(["start", "stop", "automatic"]).optional(),
    lifecycle: z.enum(["new", "resume"]).optional(),
    dispatch: z.uuid().optional(),
    state: z.enum(["busy", "idle", "ended"]),
  }),
  async handler(ctx, { receive, dispatch, lifecycle, ...input }) {
    if (!ctx.connectionId || ctx.actor.kind !== "agent")
      forbidden("An agent connection is required.");
    const lastSeen = ctx.now.toISOString();
    const identity = and(
      eq(harnessSession.connectionId, ctx.connectionId),
      eq(harnessSession.harness, input.harness),
      eq(harnessSession.session, input.session),
    );
    const existing =
      dispatch &&
      (await ctx.db.query.harnessSession.findFirst({
        where: identity,
        columns: { id: true },
      }));
    const expected = existing
      ? await pendingDispatch(ctx, existing.id, dispatch)
      : undefined;
    if (receive === "start" && lifecycle !== "resume" && !expected) {
      // Keep old wait ownership on its retired row when the native name is reused.
      await ctx.db
        .update(harnessSession)
        .set({
          state: "retired",
          session: sql`${harnessSession.id}::text`,
          thread: null,
          harness: "retired",
          generation: sql`${harnessSession.generation} + 1`,
        })
        .where(identity);
    }
    const [row] = await ctx.db
      .insert(harnessSession)
      .values({ ...input, lastSeen, connectionId: ctx.connectionId })
      .onConflictDoUpdate({
        target: [
          harnessSession.connectionId,
          harnessSession.harness,
          harnessSession.session,
        ],
        set: {
          ...input,
          lastSeen,
          generation: sql`${harnessSession.generation} + 1`,
        },
      })
      .returning({ id: harnessSession.id });
    const [waiting] =
      input.state === "idle"
        ? await ctx.db
            .select({ id: request.id })
            .from(sessionSubject)
            .innerJoin(request, eq(request.id, sessionSubject.subject))
            .where(
              and(
                eq(sessionSubject.sessionId, row.id),
                eq(request.requesterId, ctx.actor.id),
                isNull(request.answeredAt),
                isNull(request.stoppedAt),
              ),
            )
            .orderBy(desc(request.createdAt))
            .limit(1)
        : [];
    // A daemon can start its hook after the queue process exited. Acknowledge its
    // pending dispatch after the hook writes its response. Until then retries of
    // SessionStart also suppress manual recovery.
    const automatic = receive === "automatic" || !!expected;
    const dispatchId = expected?.id ?? null;
    const batch =
      receive && receive !== "automatic" && !automatic
        ? await receiveSessionSignals.run(ctx, {
            session: row.id,
            mode: receive,
          })
        : automatic
          ? {
              id: null,
              events: [],
              known: true,
              enabled: ctx.actor.wakeEnabled,
            }
          : undefined;
    // A hook can time out after the HTTP response and before stdout reaches the harness.
    if (batch?.id)
      await recordReceipt.run(ctx, { batch: batch.id, status: "uncertain" });
    return {
      ...row,
      waiting: waiting?.id ?? null,
      guidance:
        waiting && receive === "stop" ? await wakeGuidance(ctx) : undefined,
      batch,
      dispatch: dispatchId,
    };
  },
});

export async function registeredSessions(ctx: OpContext, waiting = false) {
  const cutoff = new Date(ctx.now.getTime() - 24 * 3600000).toISOString();
  const rows = await ctx.db
    .select({ session: harnessSession, taskNum: task.num })
    .from(harnessSession)
    .leftJoin(
      task,
      and(
        eq(harnessSession.taskId, task.id),
        requestTaskVisibility(ctx, task.id),
      ),
    )
    .innerJoin(
      agentConnection,
      eq(harnessSession.connectionId, agentConnection.id),
    )
    .where(
      and(
        ctx.actor.kind === "agent"
          ? eq(agentConnection.agentId, ctx.actor.id)
          : eq(agentConnection.ownerId, ctx.actor.id),
        isNull(agentConnection.revokedAt),
        or(
          isNull(agentConnection.expiresAt),
          gt(agentConnection.expiresAt, ctx.now.toISOString()),
        ),
        sql`${harnessSession.harness} not in ('listener', 'retired')`,
        or(
          gt(harnessSession.lastSeen, cutoff),
          sql`exists(select 1 from ${sessionWake} where ${sessionWake.sessionId}=${harnessSession.id} and ${sessionWake.at}>${cutoff})`,
          waiting
            ? sql`exists (select 1 from ${sessionSubject} where ${sessionSubject.sessionId} = ${harnessSession.id} and (${sessionSubject.satisfied} is null or not exists (select 1 from session_signal r where r.cursor = ${sessionSubject.satisfied} and r.recipient = case when ${sessionSubject.condition}='filed' then 'any' else ${harnessSession.id}::text end and r.status in ('queued','delivered','closed'))))`
            : undefined,
        ),
      ),
    )
    .orderBy(desc(harnessSession.lastSeen));
  return rows.map(({ session, taskNum }) => ({
    ...session,
    taskNum,
    taskId: taskNum === null ? null : session.taskId,
  }));
}

export async function visibleSessions(ctx: OpContext, waiting = false) {
  const rows = await registeredSessions(ctx, waiting);
  const ids = rows.map((row) => row.id);
  const candidates = ids.length
    ? await ctx.db
        .select({
          id: sessionWake.id,
          cursor: sessionWake.cursor,
          sessionId: sessionWake.sessionId,
          at: sessionWake.at,
          status: sessionWake.status,
          reason: sessionWake.reason,
          kind: agentSignal.kind,
          taskId: agentSignal.taskId,
          requestId: agentSignal.requestId,
          key: agentSignal.key,
          connectionId: agentSignal.connectionId,
        })
        .from(sessionWake)
        .innerJoin(agentSignal, eq(sessionWake.cursor, agentSignal.cursor))
        .where(inArray(sessionWake.sessionId, ids))
        .orderBy(desc(sessionWake.at), desc(sessionWake.cursor), sessionWake.id)
        .limit(100)
    : [];
  const visible = new Set(
    (await readableSignals(ctx, candidates)).map((row) => row.id),
  );
  const receipts = candidates.flatMap(
    ({
      key: _key,
      connectionId: _connection,
      taskId,
      requestId,
      kind,
      ...row
    }) => {
      if (visible.has(row.id))
        return [{ ...row, kind, task: taskId, request: requestId }];
      // Owners can diagnose their installation's delivery without learning the signal subject.
      return ctx.actor.kind === "human"
        ? [{ ...row, kind: "update", task: null, request: null }]
        : [];
    },
  );
  const reasonCodes: Record<string, string> = {
    "Waking disabled": "disabled",
    "Daily wake limit": "daily",
    "Session wake limit": "interval",
  };
  return rows.map((session) => ({
    ...session,
    wakes: receipts
      .filter((row) => row.sessionId === session.id)
      .slice(0, 5)
      .map((row) => ({
        ...row,
        reasonCode: (row.reason && reasonCodes[row.reason]) || row.status,
        outputPath:
          row.reason &&
          !reasonCodes[row.reason] &&
          (row.reason.startsWith("/") || /^[A-Za-z]:[\\/]/.test(row.reason))
            ? row.reason
            : null,
      })),
  }));
}

const list = defineOp({
  name: "session.list",
  summary: "List my recent agent sessions.",
  kind: "read",
  mcp: "code-only",
  input: z.strictObject({ waiting: z.boolean().optional() }),
  async handler(ctx, { waiting }) {
    const rows = await visibleSessions(ctx, waiting);
    const wake = await connectionWakeStatus(ctx);
    return {
      sessions: rows,
      listenerMode: listenerMode(ctx.actor.kind, ctx.connectionId, ctx.scopes),
      connections: Array.from(wake, ([id, { client, reason }]) => ({
        id,
        client,
        wakeStatus: reason,
      })),
    };
  },
});
export const sessionOps = [touch, list] as const;

export async function writingSession(ctx: OpContext) {
  if (!ctx.harnessSession || !ctx.connectionId) return;
  const [session] = await ctx.db
    .select({ id: harnessSession.id })
    .from(harnessSession)
    .where(
      and(
        eq(harnessSession.connectionId, ctx.connectionId),
        inArray(harnessSession.state, ["idle", "busy"]),
        or(
          eq(harnessSession.session, ctx.harnessSession),
          eq(harnessSession.thread, ctx.harnessSession),
        ),
      ),
    )
    .orderBy(desc(harnessSession.lastSeen))
    .limit(1);
  return session;
}

export async function recordSessionSubjects(
  ctx: OpContext,
  audit: Audit,
  session: Awaited<ReturnType<typeof writingSession>>,
) {
  if (!session || !audit.eventIds.length) return;
  const rows = await ctx.db
    .select({ changes: event.changes })
    .from(event)
    .where(inArray(event.id, audit.eventIds));
  let taskId: string | undefined;
  const subjects = new Map<string, string>();
  for (const { changes } of rows)
    for (const change of changes) {
      if (change.entity === "task") taskId = change.id;
      if (typeof change.after?.taskId === "string")
        taskId = change.after.taskId;
      if (
        change.entity === "key_lease" &&
        !change.before &&
        change.after?.requesterId === ctx.actor.id &&
        typeof change.after.batchId === "string"
      )
        subjects.set(change.after.batchId, "filed");
      if (
        change.entity === "request" &&
        !change.before &&
        change.after?.requesterId === ctx.actor.id
      )
        subjects.set(
          keyReviewBatch(change.after.approval) ?? change.id,
          "filed",
        );
      if (change.entity === "task") {
        if (
          change.after?.askedBy === ctx.actor.id &&
          Array.isArray(change.after.options) &&
          change.after.options.length &&
          JSON.stringify(change.after.options) !==
            JSON.stringify(change.before?.options)
        )
          subjects.set(change.id, "answer");
        if (
          typeof change.after?.blocker === "string" &&
          !change.before?.blocker
        )
          subjects.set(change.id, "unblock");
      }
    }
  if (taskId)
    await ctx.db
      .update(harnessSession)
      .set({ taskId })
      .where(eq(harnessSession.id, session.id));
  if (subjects.size)
    await ctx.db
      .insert(sessionSubject)
      .values(
        [...subjects].map(([subject, condition]) => ({
          agentId: ctx.actor.id,
          subject,
          condition,
          sessionId: session.id,
        })),
      )
      .onConflictDoNothing();
}
