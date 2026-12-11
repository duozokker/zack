import { randomUUID } from "node:crypto";
import {
  and,
  asc,
  count,
  desc,
  eq,
  exists,
  getTableColumns,
  gt,
  gte,
  inArray,
  isNull,
  lte,
  ne,
  notExists,
  or,
  sql,
} from "drizzle-orm";
import { z } from "zod";
import {
  actor,
  agentConnection,
  agentRun,
  agentSignal,
  event,
  harnessSession,
  request as requestRow,
  runSignalReceipt,
  sessionSignal,
  sessionSubject,
  sessionWake,
  worker,
} from "../db/schema.ts";
import { forbidden, found, validation } from "../errors.ts";
import { defineOp, type OpContext } from "./define.ts";
import { getTask, recordId, taskRef } from "./fields.ts";
import { activeRecipient, readableSignals } from "./recipients.ts";
import { closedSignal, keyBatchRef } from "./request-access.ts";
import { registeredSessions } from "./sessions.ts";
import { taskSignalTransition } from "./wait.ts";

/**
 * State                 Event under the write lock                 Next state / expiry
 * pending               Eligible reader wins                      claimed (one-hour lease)
 * claimed               Lease expires before handoff              pending, any eligible consumer
 * claimed               Generation or visibility changed          released, route again
 * claimed               Owner paused wakes before handoff         deferred, recover on manual start
 * claimed               Dispatcher fences the same generation     handed / queueing (one-hour lease)
 * handed / queueing      Lost reply, same unsent dispatch          same fence, one local launch marker
 * handed / queueing      Lease expires, acceptance unknown         uncertain
 * handed / queueing      Input provably never reached command     failed_before_input, retry after lease
 * handed / queueing      Native consumer accepted                 delivered / queued, terminal
 * claimed (hook)         Response may reach stdout                 uncertain until output callback
 * uncertain (hook)       Successful stdout callback                delivered, terminal
 * uncertain              Manual recovery                          claimed, with possiblySeen and cursor
 * uncertain (runner)     Same journal proves no launch marker      handed / queueing, same dispatch
 * deferred (interval)    Previous paid wake is one minute old      pending
 * deferred (owner/cap)   Manual start                             claimed
 * closed                 Question settled                         terminal, no turn
 *
 * Only the owning connection can acknowledge. A headless dispatch expecting a
 * start hook correlates it by exact ID until acknowledgement or lease expiry.
 * The runner persists its result before posting it. Retrying that receipt
 * cannot launch the native command again or create a second audit entry.
 */
const claimCutoff = (now: Date) => new Date(+now - 3_600_000).toISOString();

export async function pendingDispatch(
  ctx: OpContext,
  session: string,
  dispatch?: string,
) {
  if (!dispatch) return;
  const [expected] = await ctx.db
    .select({ id: sessionWake.id })
    .from(sessionWake)
    .where(
      and(
        eq(sessionWake.sessionId, session),
        eq(sessionWake.awaitingStart, true),
        gt(sessionWake.at, claimCutoff(ctx.now)),
        eq(sessionWake.id, dispatch),
      ),
    )
    .orderBy(sessionWake.at, sessionWake.id)
    .limit(1);
  return expected;
}

export const receiveSessionSignals = defineOp({
  name: "session.receive",
  summary: "Claim addressed updates.",
  kind: "write",
  mcp: "code-only",
  input: z.strictObject({
    session: recordId.optional(),
    focus: z
      .enum(["outcome", "follow-up", "task-answer", "task-end"])
      .optional(),
    request: recordId.optional(),
    task: taskRef.optional(),
    cursors: z.array(z.number().int().positive()).max(500).optional(),
    mode: z.enum(["start", "stop", "runner", "wait", "bind"]),
  }),
  async handler(
    ctx,
    { session: registered, mode, cursors, request, task, focus },
  ) {
    if (!ctx.connectionId || ctx.actor.kind !== "agent")
      forbidden("An agent connection is required.");
    if (mode === "wait" && focus && !cursors)
      validation(
        "A focused listener must claim the outcome cursors returned by the read.",
      );
    const sessions = await registeredSessions(ctx, true);
    // A standalone CLI listener has no harness identity. Its reservation is
    // owned by its authenticated connection just like a registered session's.
    const listener = !registered && mode === "wait";
    const [standalone] = listener
      ? await ctx.db
          .insert(harnessSession)
          .values({
            connectionId: ctx.connectionId,
            harness: "listener",
            session: "cli-wait",
            machine: "",
            lastSeen: ctx.now.toISOString(),
            state: "ended",
          })
          .onConflictDoUpdate({
            target: [
              harnessSession.connectionId,
              harnessSession.harness,
              harnessSession.session,
            ],
            set: { lastSeen: ctx.now.toISOString() },
          })
          .returning()
      : [];
    const target = found(
      standalone ??
        sessions.find(
          (row) =>
            row.id === registered && row.connectionId === ctx.connectionId,
        ),
      "Session",
    );
    const session = target.id;
    const start = mode === "start";
    const [connection] = await ctx.db
      .select()
      .from(agentConnection)
      .where(eq(agentConnection.id, target.connectionId));
    const enabled = ctx.actor.wakeEnabled && connection.wakeEnabled;
    if (mode === "bind") {
      if (!task || !registered)
        validation("A task wait requires its registered session.");
      const subject = await getTask(ctx, task);
      if (
        subject.answer ||
        subject.status === "done" ||
        subject.status === "trash"
      )
        return { id: null, events: [], known: true, enabled };
      await ctx.db
        .insert(sessionSubject)
        .values({
          agentId: ctx.actor.id,
          sessionId: session,
          subject: subject.id,
          condition: "approval",
        })
        .onConflictDoNothing();
      return { id: null, events: [], known: true, enabled };
    }
    // A lost process cannot prove that a launch consumed no input.
    const expired = await ctx.db
      .update(sessionWake)
      .set({ status: "uncertain", awaitingStart: false })
      .where(
        and(
          inArray(
            sessionWake.sessionId,
            ctx.db
              .select({ id: harnessSession.id })
              .from(harnessSession)
              .where(eq(harnessSession.connectionId, ctx.connectionId)),
          ),
          inArray(sessionWake.status, ["handed", "queueing"]),
          lte(sessionWake.at, claimCutoff(ctx.now)),
        ),
      )
      .returning({ id: sessionWake.id });
    if (expired.length)
      await ctx.db
        .update(sessionSignal)
        .set({ status: "uncertain" })
        .where(
          inArray(
            sessionSignal.batch,
            expired.map((row) => row.id),
          ),
        );
    const workers = await ctx.db
      .select({ machine: worker.machine })
      .from(worker)
      .where(
        and(
          eq(worker.agentId, ctx.actor.id),
          eq(worker.state, "ready"),
          gt(worker.lastSeen, new Date(+ctx.now - 40000).toISOString()),
        ),
      );
    const recentSessions = sessions.filter(
      (row) => Date.parse(row.lastSeen) > +ctx.now - 86400000,
    );
    const fallback = recentSessions.find(
      (row) =>
        row.state === "idle" &&
        workers.some((worker) => worker.machine === row.machine),
    );
    const taskId =
      task === undefined ? undefined : (await getTask(ctx, task)).id;
    if (!(await activeRecipient(ctx.db, ctx.actor.id)))
      return { id: null, events: [], known: false, enabled: false };
    const recipient = sql<string>`coalesce((select w.session_id::text from session_subject w join harness_session h on h.id=w.session_id where w.condition <> 'filed' and w.satisfied=${agentSignal.cursor} and ${listener ? sql`h.connection_id=${ctx.connectionId}` : sql`h.id=${session}`} order by w.session_id limit 1), 'any')`;
    const match = and(
      mode !== "wait" ? gt(agentSignal.cursor, ctx.actor.wakeAfter) : undefined,
      or(
        sql`${recipient} <> 'any'`,
        and(
          notExists(
            ctx.db
              .select({ id: agentRun.id })
              .from(agentRun)
              .where(
                and(
                  eq(agentRun.agentId, ctx.actor.id),
                  eq(agentRun.taskId, agentSignal.taskId),
                  isNull(agentSignal.connectionId),
                  eq(agentSignal.kind, "task"),
                  gt(agentSignal.cursor, agentRun.listenAfter),
                  isNull(agentRun.endedAt),
                ),
              ),
          ),
          // Managed runs use their dedicated lease, answer snapshot and receipt.
          notExists(
            ctx.db
              .select({ id: runSignalReceipt.runId })
              .from(runSignalReceipt)
              .where(eq(runSignalReceipt.cursor, agentSignal.cursor)),
          ),
          notExists(
            ctx.db
              .select({ id: agentRun.id })
              .from(agentRun)
              .where(
                and(
                  eq(agentRun.agentId, ctx.actor.id),
                  eq(agentRun.resumeSignalCursor, agentSignal.cursor),
                ),
              ),
          ),
          notExists(
            ctx.db
              .select({ id: requestRow.id })
              .from(requestRow)
              .innerJoin(agentRun, eq(agentRun.id, requestRow.runId))
              .where(
                and(
                  eq(requestRow.id, agentSignal.requestId),
                  // A managed run owns the outcomes of requests it filed, including
                  // those addressed to its asking installation.
                  inArray(agentSignal.kind, ["request_follow_up", "outcome"]),
                  isNull(agentRun.endedAt),
                  eq(agentRun.agentId, ctx.actor.id),
                ),
              ),
          ),
        ),
      ),
      eq(agentSignal.agentId, ctx.actor.id),
      request
        ? or(
            eq(agentSignal.requestId, request),
            inArray(
              agentSignal.requestId,
              ctx.db
                .select({ id: requestRow.id })
                .from(requestRow)
                .where(eq(keyBatchRef, request)),
            ),
          )
        : undefined,
      focus === "outcome"
        ? eq(agentSignal.kind, "outcome")
        : focus === "follow-up"
          ? eq(agentSignal.kind, "request_follow_up")
          : focus === "task-answer" || focus === "task-end"
            ? taskSignalTransition(focus)
            : undefined,
      taskId ? eq(agentSignal.taskId, taskId) : undefined,
      cursors ? inArray(agentSignal.cursor, cursors) : undefined,
    );

    const deferred: { cursor: number; until: string; state?: "in_flight" }[] =
      [];
    const consumed: number[] = [];
    const candidates = await ctx.db
      .select({
        ...getTableColumns(agentSignal),
        closed: closedSignal(ctx.now),
        previous: sessionSignal.status,
        previousBatch: sessionSignal.batch,
        priorReason: sessionSignal.reason,
        inFlight: sql<boolean>`coalesce(${sessionSignal.status} in ('handed','queueing','uncertain','failed') or
          (${sessionSignal.status} in ('claimed','failed_before_input') and ${sessionSignal.at} > ${claimCutoff(ctx.now)}),false)`,
        recipient,
        reviewBatch: sql<string | null>`${keyBatchRef}`,
        // Existing takeover outcomes predate sender attribution. A request
        // has one final answer, whose signer is recorded in its audit event.
        sender: sql<
          string | null
        >`coalesce(${actor.handle}, case when ${agentSignal.kind} = 'outcome' and ${agentSignal.message} = 'request.answer · read request.wait' then (
          select signer.handle from ${event} join ${actor} signer on signer.id = ${event.actorId}
          where ${event.entity} = 'request' and ${event.entityId} = ${agentSignal.requestId} and ${event.op} = 'request.answer'
          order by ${event.at} desc limit 1
        ) end)`,
      })
      .from(agentSignal)
      .leftJoin(actor, eq(actor.id, agentSignal.actorId))
      .leftJoin(requestRow, eq(requestRow.id, agentSignal.requestId))
      .leftJoin(
        sessionSignal,
        and(
          eq(sessionSignal.cursor, agentSignal.cursor),
          eq(sessionSignal.recipient, recipient),
        ),
      )
      .where(
        and(
          match,
          mode === "wait"
            ? undefined
            : or(
                isNull(sessionSignal.cursor),
                and(
                  eq(sessionSignal.status, "deferred"),
                  eq(sessionSignal.reason, "Session wake limit"),
                  lte(
                    sessionSignal.at,
                    new Date(+ctx.now - 60000).toISOString(),
                  ),
                ),
                start
                  ? inArray(sessionSignal.status, [
                      "deferred",
                      "failed",
                      "failed_before_input",
                      "uncertain",
                    ])
                  : undefined,
                and(
                  inArray(sessionSignal.status, [
                    "claimed",
                    "failed_before_input",
                  ]),
                  lte(sessionSignal.at, claimCutoff(ctx.now)),
                ),
              ),
        ),
      )
      .orderBy(
        sql`case when ${sessionSignal.cursor} is null then 0 else 1 end`,
        asc(sessionSignal.at),
        asc(agentSignal.cursor),
      );
    const pending = await readableSignals(ctx, candidates);
    if (!pending.length) {
      const known =
        (request || taskId) &&
        (
          await readableSignals(
            ctx,
            await ctx.db.select().from(agentSignal).where(match),
          )
        ).length;
      return { id: null, events: [], known: !!known, enabled };
    }
    const bindings = await ctx.db
      .select({
        subject: sessionSubject.subject,
        condition: sessionSubject.condition,
        satisfied: sessionSubject.satisfied,
        connectionId: harnessSession.connectionId,
        sessionId: sessionSubject.sessionId,
        state: harnessSession.state,
      })
      .from(sessionSubject)
      .innerJoin(
        harnessSession,
        eq(harnessSession.id, sessionSubject.sessionId),
      )
      .where(
        and(
          eq(sessionSubject.agentId, ctx.actor.id),
          or(
            inArray(
              sessionSubject.satisfied,
              pending.map((row) => row.cursor),
            ),
            inArray(
              sessionSubject.subject,
              pending.flatMap((row) =>
                [row.requestId, row.reviewBatch, row.keyBatchId].filter(
                  (id): id is string => !!id,
                ),
              ),
            ),
          ),
        ),
      );
    const map = new Map(
      bindings
        .filter((row) => row.condition === "filed")
        .map((row) => [row.subject, row]),
    );
    const midnight = new Date(ctx.now);
    midnight.setUTCHours(0, 0, 0, 0);
    const automaticBudget = and(
      inArray(sessionWake.mode, ["runner", "stop", "wait"]),
      inArray(sessionWake.status, [
        "recovered",
        "claimed",
        "handed",
        "failed",
        "failed_before_input",
        "delivered",
        "uncertain",
        "queueing",
        "queued",
      ]),
    );
    const [daily] = await ctx.db
      .select({ n: count() })
      .from(sessionWake)
      .innerJoin(agentSignal, eq(agentSignal.cursor, sessionWake.cursor))
      .where(
        and(
          eq(agentSignal.agentId, ctx.actor.id),
          gte(sessionWake.at, midnight.toISOString()),
          automaticBudget,
        ),
      );
    const [recent] = await ctx.db
      .select({ at: sessionWake.at })
      .from(sessionWake)
      .where(
        and(
          eq(sessionWake.sessionId, session),
          gt(sessionWake.at, new Date(+ctx.now - 60000).toISOString()),
          automaticBudget,
        ),
      )
      .orderBy(desc(sessionWake.at))
      .limit(1);
    const events = [];
    const batches = new Map<string | null, string>();
    let bytes = 2;
    let reservations = 0;
    const recovered = new Set<string>();
    for (const {
      sender,
      previous,
      previousBatch,
      inFlight,
      priorReason,
      recipient: slot,
      closed,
      reviewBatch,
      ...signal
    } of pending) {
      const batchSubject = signal.keyBatchId;
      const matched = bindings.filter(
        (row) => row.condition !== "filed" && row.satisfied === signal.cursor,
      );
      const waiter = matched.find((row) => row.sessionId === slot);
      if (matched.length && !waiter) continue;
      const binding =
        waiter ??
        map.get(batchSubject ?? "") ??
        map.get(signal.requestId ?? "") ??
        map.get(reviewBatch ?? "");
      if (
        batchSubject &&
        signal.connectionId &&
        binding &&
        binding.connectionId !== signal.connectionId
      )
        continue;
      const bound =
        !signal.connectionId || binding?.connectionId === signal.connectionId
          ? binding
          : undefined;
      if (
        target.state === "replacing" ||
        bound?.state === "replacing" ||
        bound?.state === "retired"
      )
        continue;
      if (
        mode === "wait" &&
        previous &&
        ["delivered", "queued", "closed"].includes(previous)
      ) {
        consumed.push(signal.cursor);
        continue;
      }
      if (mode === "wait" && inFlight) {
        deferred.push({
          cursor: signal.cursor,
          until: new Date(+ctx.now + 1000).toISOString(),
          state: "in_flight",
        });
        continue;
      }
      const origin = bound
        ? sessions.find((row) => row.id === bound.sessionId)
        : signal.taskId
          ? recentSessions.find(
              (row) =>
                row.taskId === signal.taskId &&
                (!signal.connectionId ||
                  row.connectionId === signal.connectionId),
            )
          : undefined;
      if (listener) {
        if (bound && bound.connectionId !== ctx.connectionId) continue;
      } else {
        if (signal.connectionId && target.connectionId !== signal.connectionId)
          continue;
        const idle = signal.connectionId
          ? recentSessions.find(
              (row) =>
                row.state === "idle" &&
                row.connectionId === signal.connectionId,
            )
          : fallback;
        // A bound wait belongs to this incarnation even while its terminal is closed.
        const eligible = bound
          ? origin
          : (origin ?? idle ?? (mode !== "runner" ? target : undefined));
        if (!eligible || eligible.id !== session) continue;
      }
      if (
        !bound &&
        !listener &&
        Date.parse(target.lastSeen) < +ctx.now - 86400000
      )
        continue;
      if (
        mode === "runner" &&
        target.state === "busy" &&
        Date.parse(target.lastSeen) > +ctx.now - 86400000
      )
        continue;
      const reason = closed
        ? "Question closed"
        : start
          ? null
          : !enabled
            ? "Waking disabled"
            : daily.n >= 20
              ? "Daily wake limit"
              : recent
                ? "Session wake limit"
                : null;
      if (mode === "wait" && reason && !closed) {
        const until =
          reason === "Session wake limit" && recent
            ? Date.parse(recent.at) + 60000
            : reason === "Daily wake limit"
              ? +midnight + 86400000
              : +ctx.now + 60000;
        deferred.push({
          cursor: signal.cursor,
          until: new Date(until).toISOString(),
        });
        if (previous === "deferred" && priorReason === reason) continue;
      }
      const status = closed ? "closed" : reason ? "deferred" : "claimed";
      const item = {
        at: signal.at,
        cursor: signal.cursor,
        kind: signal.kind,
        hop: signal.hop,
        sender,
        task: signal.taskId,
        request: signal.requestId,
        batch: batchSubject ?? reviewBatch ?? null,
        key: signal.key,
        possiblySeen: previous === "uncertain" || previous === "failed",
      };
      const size = Buffer.byteLength(JSON.stringify(item)) + 1;
      if (reservations >= 16 || bytes + size > 16384) {
        if (mode !== "wait") break;
        deferred.push({ cursor: signal.cursor, until: ctx.now.toISOString() });
        continue;
      }
      reservations++;
      if (
        previousBatch &&
        previous &&
        ["claimed", "handed", "failed", "uncertain"].includes(previous)
      )
        recovered.add(previousBatch);
      let id = batches.get(reason);
      if (!id) {
        id = randomUUID();
        batches.set(reason, id);
        await ctx.db.insert(sessionWake).values({
          id,
          sessionId: session,
          generation: target.generation,
          cursor: signal.cursor,
          at: ctx.now.toISOString(),
          mode,
          status,
          reason,
        });
      }
      const receipt = {
        sessionId: session,
        batch: id,
        at:
          reason === "Session wake limit" && recent
            ? recent.at
            : ctx.now.toISOString(),
        status,
        reason,
      };
      await ctx.db
        .insert(sessionSignal)
        .values({ cursor: signal.cursor, recipient: slot, ...receipt })
        .onConflictDoUpdate({
          target: [sessionSignal.cursor, sessionSignal.recipient],
          set: receipt,
        });
      if (!reason) {
        events.push(item);
        bytes += size;
      }
    }
    // A holder must never confirm or forward an old batch after even one of its cursors moved.
    if (recovered.size)
      await ctx.db
        .update(sessionWake)
        .set({ status: "recovered" })
        .where(inArray(sessionWake.id, [...recovered]));
    return {
      id: batches.get(null) ?? null,
      events,
      consumed,
      deferred: deferred.sort((a, b) => a.cursor - b.cursor),
      known: true,
      enabled,
    };
  },
});

export const recordReceipt = defineOp({
  name: "session.receipt",
  summary: "Record delivery status.",
  kind: "write",
  mcp: "code-only",
  input: z.strictObject({
    batch: recordId,
    status: z.enum([
      "delivered",
      "started",
      "failed",
      "failed_before_input",
      "uncertain",
      "queueing",
      "queued",
      "handed",
    ]),
    reason: z.string().max(4096).optional(),
    expectStart: z.boolean().optional(),
    resume: z.boolean().optional(),
    recoverUnsent: z.boolean().optional(),
  }),
  async handler(
    ctx,
    { batch, status: disposition, reason, expectStart, resume, recoverUnsent },
  ) {
    const status =
      disposition === "failed" ? "failed_before_input" : disposition;
    if (!ctx.connectionId || ctx.actor.kind !== "agent")
      forbidden("An agent connection is required.");
    const own = ctx.db
      .select({ id: harnessSession.id })
      .from(harnessSession)
      .where(eq(harnessSession.connectionId, ctx.connectionId));
    await ctx.db
      .update(sessionWake)
      .set({ awaitingStart: false })
      .where(
        and(
          inArray(sessionWake.sessionId, own),
          eq(sessionWake.awaitingStart, true),
          lte(sessionWake.at, claimCutoff(ctx.now)),
        ),
      );
    if (status === "started") {
      const [ack] = await ctx.db
        .update(sessionWake)
        .set({ awaitingStart: false })
        .where(
          and(
            eq(sessionWake.id, batch),
            inArray(sessionWake.sessionId, own),
            eq(sessionWake.awaitingStart, true),
          ),
        )
        .returning({ id: sessionWake.id });
      return { status, accepted: !!ack };
    }
    const recoveringLaunch = recoverUnsent
      ? ["handed", "queueing", "uncertain"]
      : [];
    const from = {
      handed: ["claimed", ...(recoverUnsent ? recoveringLaunch : ["handed"])],
      queueing: [
        "claimed",
        ...(recoverUnsent ? recoveringLaunch : ["queueing"]),
      ],
      queued: ["queueing", "uncertain", "queued"],
      delivered: ["handed", "queueing", "queued", "uncertain"],
      failed_before_input:
        disposition === "failed_before_input"
          ? ["claimed", "handed", "queueing"]
          : ["claimed"],
      uncertain: ["claimed", "handed", "queueing"],
    }[status];
    if (status === "handed" || status === "queueing") {
      const [reservation] = await ctx.db
        .select({
          generation: sessionWake.generation,
          current: harnessSession.generation,
          agentEnabled: actor.wakeEnabled,
          enabled: agentConnection.wakeEnabled,
          mode: sessionWake.mode,
          harness: harnessSession.harness,
          state: harnessSession.state,
          lastSeen: harnessSession.lastSeen,
        })
        .from(sessionWake)
        .innerJoin(harnessSession, eq(harnessSession.id, sessionWake.sessionId))
        .innerJoin(
          agentConnection,
          eq(agentConnection.id, harnessSession.connectionId),
        )
        .innerJoin(actor, eq(actor.id, agentConnection.agentId))
        .where(
          and(
            eq(sessionWake.id, batch),
            eq(harnessSession.connectionId, ctx.connectionId),
            inArray(sessionWake.status, from),
          ),
        );
      if (!reservation) return { status, accepted: false };
      if (
        reservation.mode !== "start" &&
        (!reservation.agentEnabled || !reservation.enabled)
      ) {
        const deferred = { status: "deferred", reason: "Waking disabled" };
        await ctx.db
          .update(sessionWake)
          .set(deferred)
          .where(eq(sessionWake.id, batch));
        await ctx.db
          .update(sessionSignal)
          .set(deferred)
          .where(eq(sessionSignal.batch, batch));
        return { status, accepted: false };
      }
      const rows = await ctx.db
        .select({
          ...getTableColumns(agentSignal),
          closed: closedSignal(ctx.now),
        })
        .from(sessionSignal)
        .innerJoin(agentSignal, eq(agentSignal.cursor, sessionSignal.cursor))
        .where(
          and(
            eq(sessionSignal.batch, batch),
            inArray(sessionSignal.status, from),
            inArray(sessionSignal.sessionId, own),
          ),
        );
      if (
        reservation.generation !== reservation.current ||
        reservation.state === "replacing" ||
        ((resume || expectStart) && reservation.harness === "listener") ||
        ((reservation.mode === "runner" || resume || expectStart) &&
          reservation.state === "busy" &&
          Date.parse(reservation.lastSeen) > +ctx.now - 86400000) ||
        rows.some((row) => row.closed) ||
        (await readableSignals(ctx, rows)).length !== rows.length
      ) {
        // No handoff yet. Release the entire batch so its remaining visible cursors can be routed afresh.
        await ctx.db
          .update(sessionWake)
          .set({ status: "released" })
          .where(
            and(eq(sessionWake.id, batch), inArray(sessionWake.status, from)),
          );
        await ctx.db
          .delete(sessionSignal)
          .where(
            and(
              eq(sessionSignal.batch, batch),
              inArray(sessionSignal.status, from),
              inArray(sessionSignal.sessionId, own),
            ),
          );
        return { status, accepted: false };
      }
    }
    const [logged] = await ctx.db
      .update(sessionWake)
      .set({
        status,
        reason: reason ?? null,
        ...(status === "handed" || status === "queueing"
          ? {
              awaitingStart: !!expectStart,
              at: ctx.now.toISOString(),
            }
          : status === "failed_before_input"
            ? { awaitingStart: false }
            : {}),
      })
      .where(
        and(
          eq(sessionWake.id, batch),
          inArray(sessionWake.status, from),
          inArray(sessionWake.sessionId, own),
          or(
            ne(sessionWake.status, "claimed"),
            gt(sessionWake.at, claimCutoff(ctx.now)),
          ),
          exists(
            ctx.db
              .select({ cursor: sessionSignal.cursor })
              .from(sessionSignal)
              .where(
                and(
                  eq(sessionSignal.batch, batch),
                  inArray(sessionSignal.status, from),
                ),
              ),
          ),
        ),
      )
      .returning({ mode: sessionWake.mode });
    if (!logged) {
      const prior = await ctx.db.query.sessionWake.findFirst({
        where: and(
          eq(sessionWake.id, batch),
          inArray(sessionWake.sessionId, own),
          eq(sessionWake.status, status),
        ),
      });
      return { status, accepted: !!prior };
    }
    await ctx.db
      .update(sessionSignal)
      .set({ status, reason: reason ?? null })
      .where(
        and(
          eq(sessionSignal.batch, batch),
          inArray(sessionSignal.status, from),
          inArray(sessionSignal.sessionId, own),
        ),
      );
    const owner = ctx.actor.ownerId;
    if (
      logged?.mode === "runner" &&
      status === "delivered" &&
      reason &&
      owner
    ) {
      const signals = await ctx.db
        .select(getTableColumns(agentSignal))
        .from(sessionSignal)
        .innerJoin(agentSignal, eq(agentSignal.cursor, sessionSignal.cursor))
        .where(eq(sessionSignal.batch, batch));
      const subjects = new Map<string, "task" | "request">();
      for (const signal of await readableSignals(ctx, signals)) {
        if (signal.taskId) subjects.set(signal.taskId, "task");
        if (signal.requestId) subjects.set(signal.requestId, "request");
      }
      // A receipt is history for the agent and its owner. Creating a comment here would wake more agents.
      if (subjects.size)
        await ctx.db.insert(event).values(
          [...subjects].map(([entityId, entity]) => ({
            actorId: ctx.actor.id,
            via: ctx.via,
            op: "session.receipt",
            at: ctx.now.toISOString(),
            entity,
            entityId,
            changes: [],
            summary:
              "The agent continued in the background. Find the local output path in its Agents wake log.",
            audience: [ctx.actor.id, owner],
          })),
        );
    }
    return { status, accepted: true };
  },
});

export const deliveryOps = [receiveSessionSignals, recordReceipt] as const;
