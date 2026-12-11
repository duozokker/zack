import {
  and,
  asc,
  desc,
  eq,
  gt,
  gte,
  inArray,
  isNull,
  ne,
  notExists,
  notInArray,
  or,
  sql,
} from "drizzle-orm";
import type { Db } from "./db/index.ts";
import {
  actor,
  agentRun,
  agentSignal,
  event,
  type HandoffTurn,
  keyBundle,
  keyLease,
  request,
  runSignalReceipt,
  sessionSignal,
  sessionSubject,
  task,
  taskLink,
} from "./db/schema.ts";
import type { OpContext } from "./ops/define.ts";
import { isPersonal, keyRef, personOf } from "./ops/key-bundles.ts";
import { keyRequesterStatus } from "./ops/key-reviews.ts";
import {
  activeRecipient,
  mayLearn,
  readableSignals,
  type SignalRow,
  storedKey,
  storedKeyRef,
} from "./ops/recipients.ts";
import {
  closedSignal,
  keyBatchRef,
  keyReviewBatch,
} from "./ops/request-access.ts";
import { wakeText } from "./ops/request-text.ts";

export async function latestSignal(db: Db, agentId: string) {
  const [last] = await db
    .select({ cursor: agentSignal.cursor })
    .from(agentSignal)
    .where(eq(agentSignal.agentId, agentId))
    .orderBy(desc(agentSignal.cursor))
    .limit(1);
  return last?.cursor ?? 0;
}

export async function unreadRequestFollowUps(
  ctx: OpContext,
  requestId: string,
  since: number,
) {
  const rows = await ctx.db
    .select({
      cursor: agentSignal.cursor,
      actorId: agentSignal.actorId,
      question: agentSignal.message,
      requestId: agentSignal.requestId,
      taskId: agentSignal.taskId,
      key: agentSignal.key,
      connectionId: agentSignal.connectionId,
    })
    .from(agentSignal)
    .where(
      and(
        eq(agentSignal.agentId, ctx.actor.id),
        eq(agentSignal.requestId, requestId),
        eq(agentSignal.kind, "request_follow_up"),
        gt(agentSignal.cursor, since),
      ),
    )
    .orderBy(asc(agentSignal.cursor));
  return (await readableSignals(ctx, rows)).map(
    ({ cursor, actorId, question }) => ({ cursor, actorId, question }),
  );
}

export async function wakeTaskSession(
  db: Db,
  run: typeof agentRun.$inferSelect,
  now: Date,
) {
  if (
    !run.workerId ||
    run.state !== "needs_input" ||
    run.listenAfter == null ||
    run.resumeAnswer ||
    run.cancelRequestedAt ||
    run.endedAt
  )
    return;
  const recipient = await activeRecipient(db, run.agentId);
  if (!recipient) return;
  const focused = run.waitingRequestId;
  // A key wait may name either the batch or one of its reviews.
  const review =
    focused &&
    (await db.query.request.findFirst({
      where: eq(request.id, focused),
      columns: { approval: true },
    }));
  const focusedBatch = review && keyReviewBatch(review.approval);
  const receipts = db
    .select({ cursor: runSignalReceipt.cursor })
    .from(runSignalReceipt)
    .where(eq(runSignalReceipt.cursor, agentSignal.cursor));
  const candidates = await db
    .select({
      cursor: agentSignal.cursor,
      kind: agentSignal.kind,
      requestId: agentSignal.requestId,
      taskId: agentSignal.taskId,
      key: agentSignal.key,
      connectionId: agentSignal.connectionId,
      request,
    })
    .from(agentSignal)
    .leftJoin(request, eq(request.id, agentSignal.requestId))
    .where(
      and(
        eq(agentSignal.agentId, run.agentId),
        sql`not ${closedSignal(now)}`,
        eq(agentSignal.taskId, run.taskId),
        or(isNull(agentSignal.connectionId), eq(request.runId, run.id)),
        gt(agentSignal.cursor, run.listenAfter),
        notExists(receipts),
        notExists(
          db
            .select({ cursor: sessionSignal.cursor })
            .from(sessionSignal)
            .where(
              and(
                eq(sessionSignal.cursor, agentSignal.cursor),
                eq(sessionSignal.recipient, "any"),
                sql`${sessionSignal.status} <> 'deferred'`,
              ),
            ),
        ),
        focused
          ? or(
              eq(agentSignal.requestId, focused),
              and(
                eq(keyBatchRef, focusedBatch || focused),
                focusedBatch ? eq(agentSignal.kind, "outcome") : undefined,
              ),
            )
          : undefined,
        or(
          eq(agentSignal.kind, "task"),
          and(
            eq(request.runId, run.id),
            or(
              eq(agentSignal.kind, "request_follow_up"),
              eq(agentSignal.kind, "outcome"),
            ),
          ),
        ),
      ),
    )
    .orderBy(asc(agentSignal.cursor))
    .limit(20);
  const [signal] = await readableForRun(
    db,
    run,
    now,
    candidates.map((row) => ({ ...row, filedBy: row.request?.runId ?? null })),
  );
  if (signal) {
    const batch = keyReviewBatch(signal.request?.approval);
    const checksBatch = batch && signal.kind === "outcome";
    const keys = checksBatch
      ? await keyRequesterStatus(db, batch, run.agentId, now)
      : null;
    if (checksBatch && (!keys || keys.pending.length)) return;
    await db
      .update(agentRun)
      .set({
        // A follow-up wakes the session without acknowledging a request outcome.
        waitingRequestId:
          signal.kind === "outcome" ? (batch ?? signal.requestId) : null,
        resumeSignalCursor: signal.cursor,
        resumeAnswer: String(signal.cursor),
      })
      .where(and(eq(agentRun.id, run.id), isNull(agentRun.resumeAnswer)));
  }
}

/**
 * Rule E at continuation: an answer a signal queued for a run is handed out
 * only while that signal still passes readableSignals for the run's agent.
 * A person's answer (no signal) always stands.
 */
export async function resumeReadable(
  db: Db,
  run: typeof agentRun.$inferSelect,
  now: Date,
) {
  if (run.resumeSignalCursor === null) return true;
  const [signal] = await db
    .select({
      requestId: agentSignal.requestId,
      taskId: agentSignal.taskId,
      key: agentSignal.key,
      connectionId: agentSignal.connectionId,
      filedBy: request.runId,
    })
    .from(agentSignal)
    .leftJoin(request, eq(request.id, agentSignal.requestId))
    .where(eq(agentSignal.cursor, run.resumeSignalCursor));
  return !!signal && (await readableForRun(db, run, now, [signal])).length > 0;
}

/**
 * Rule E for a run's session: readableSignals as the run's agent. The run
 * that filed a request (`filedBy`) is the installation that asked, so that
 * request's signals are for this session; any other connection's are not.
 */
async function readableForRun<T extends SignalRow & { filedBy: string | null }>(
  db: Db,
  run: typeof agentRun.$inferSelect,
  now: Date,
  rows: T[],
) {
  const agent = await db.query.actor.findFirst({
    where: eq(actor.id, run.agentId),
  });
  if (!agent) return [];
  return readableSignals(
    { db, now, actor: agent } as OpContext,
    rows.map((row) =>
      row.filedBy === run.id ? { ...row, connectionId: null } : row,
    ),
  );
}

/** Agent-caused signals in a row on one task stop here (see agentSignal.hop). */
export const signalHopCap = 8;

const shortText = (value: unknown, max = 300) => {
  const text = String(value ?? "")
    .replace(/\s+/g, " ")
    .trim();
  return text.length > max ? `${text.slice(0, max - 1)}…` : text;
};

/**
 * Who waits on a stored key: agents with an open key request for its
 * collection or its name, the assignees of the tasks those requests were
 * filed for, and agents with an open credential hand-over naming the key.
 * Read from stored rows only, never from free text.
 */
async function keyWaiters(db: Db, row: Record<string, unknown>, at: string) {
  const [bundle] = await db
    .select()
    .from(keyBundle)
    .where(eq(keyBundle.id, String(row.bundleId)));
  if (!bundle) return null;
  const name = String(row.name);
  const ref = keyRef(bundle, name);
  // A personal collection's names are its person's: only their own agents hear.
  const personal = isPersonal(bundle);
  const leases = await db
    .select()
    .from(keyLease)
    .where(
      and(
        isNull(keyLease.revokedAt),
        ne(keyLease.stage, "refused"),
        sql`not (${keyLease.context} ? 'withdrawn')`,
        sql`coalesce(${keyLease.expiresAt}, (${keyLease.context}->>'deadline')::timestamptz) > ${at}::timestamptz`,
        or(
          eq(keyLease.bundleId, bundle.id),
          sql`${keyLease.requested} @> array[${name}]::text[]`,
        ),
        personal ? eq(keyLease.personId, bundle.ownerId) : undefined,
      ),
    );
  const candidates = await db
    .select({
      id: request.id,
      requesterId: request.requesterId,
      taskId: request.taskId,
      key: sql<string>`${request.handoff}->>'key'`,
      from: sql<string | null>`${request.handoff}->>'fromConnectionId'`,
      asker: actor,
    })
    .from(request)
    .innerJoin(actor, eq(actor.id, request.requesterId))
    .where(
      and(
        sql`${request.handoff}->>'key' is not null`,
        sql`(${request.handoff}->>'key' = ${name} or split_part(${request.handoff}->>'key', '/', 2) = ${name})`,
        isNull(request.answeredAt),
        isNull(request.stoppedAt),
        isNull(request.fallbackAt),
        gt(request.deadline, at),
      ),
    );
  // A hand-over's key as its asker named it: `personal` is the asker's own.
  const handoffs = candidates.filter((item) => {
    const wanted = storedKeyRef(item.key, personOf(item.asker));
    return wanted.collection === null || wanted.collection === bundle.name;
  });
  return { ref, collection: bundle.name, leases, handoffs };
}

/** Project addressed facts inside the audit transaction, while the assignee is known. */
export async function addressAgentChanges(
  db: Db,
  entry: typeof event.$inferSelect,
) {
  const relevant = entry.changes.filter(
    (c) =>
      ["request", "task", "comment", "key_version"].includes(c.entity) &&
      c.after,
  );
  if (!relevant.length) return;
  const sender = entry.actorId
    ? await db.query.actor.findFirst({
        where: eq(actor.id, entry.actorId),
        columns: { kind: true, handle: true, ownerId: true },
      })
    : undefined;
  const by = sender ? `@${sender.handle}` : "Zack";
  const agentSender = sender && sender.kind === "agent";
  type Signal = typeof agentSignal.$inferInsert & { chained?: boolean };
  const signals = new Map<string, Signal>();
  /**
   * One signal per receiver per cause: the first fact recorded for a cause
   * wins. A `chained` signal counts hops on the task it is about (its
   * taskId, the one id for counting and lookup) and stops at the cap.
   */
  function add(
    agentId: unknown,
    taskId: unknown,
    requestId: string | null,
    kind: string,
    message: string,
    options: {
      batchKey?: string;
      cause?: string;
      connectionId?: string | null;
      chained?: boolean;
      /** The stored key this signal names (`collection/NAME`). */
      key?: string;
      /** The key.request batch a stored-key signal answers. */
      keyBatchId?: string;
    } = {},
  ) {
    if (
      typeof agentId !== "string" ||
      // An agent hears about its own act only as an outcome, or when the
      // act was addressed to its installation on another machine.
      (agentId === entry.actorId && kind !== "outcome" && !options.connectionId)
    )
      return;
    const signal: Signal = {
      agentId,
      taskId: typeof taskId === "string" ? taskId : null,
      requestId,
      actorId: entry.actorId,
      kind,
      message: wakeText(message),
      connectionId: options.connectionId ?? null,
      at: entry.at,
      chained: options.chained,
      key: options.key,
      keyBatchId: options.keyBatchId,
      sourceEventId: entry.id,
    };
    // Returning an answered task also changes its assignee and adds an answer
    // comment. They describe the same answer to this recipient.
    const answerCause =
      entry.op === "task.answer" && typeof taskId === "string"
        ? `task:${taskId}`
        : null;
    const key = answerCause
      ? `${agentId}|${answerCause}`
      : options.batchKey
        ? `${agentId}|${options.batchKey}`
        : options.cause
          ? `${agentId}|${options.cause}`
          : JSON.stringify(signal);
    if (
      !signals.has(key) ||
      (answerCause && kind === "task" && options.cause === answerCause)
    )
      signals.set(key, signal);
  }
  for (const change of relevant) {
    const row = change.after;
    if (!row) continue;
    const before = change.before;
    if (change.entity === "request") {
      const handoff = row.handoff as {
        connectionId?: string;
        fromConnectionId?: string;
        form?: string;
      } | null;
      // Target-side signals go to the addressed installation, asker-side
      // ones back to the one that asked.
      const toTarget = { connectionId: handoff?.connectionId };
      const toAsker = { connectionId: handoff?.fromConnectionId };
      const question = handoff?.form === "question";
      const withdrawn = row.stoppedAt && !before?.stoppedAt && !row.answeredAt;
      const expired = row.fallbackAt && !before?.fallbackAt && !row.answeredAt;
      const thread = (row.handoff as { thread?: HandoffTurn[] } | null)?.thread;
      const settled =
        entry.op === "request.answer" &&
        row.answeredAt !== before?.answeredAt &&
        thread?.at(-1)?.final
          ? thread.at(-1)
          : undefined;
      // The asker or an owner settled the thread: the receiver stops.
      if (
        settled &&
        settled.side !== "receiver" &&
        row.targetId &&
        ["once", "standing", "preset"].includes(String(row.decision))
      )
        add(
          row.targetId,
          row.taskId,
          change.id,
          "settled",
          `@${settled.by} settled request ${change.id}: ${settled.text.slice(0, 300)} · no more work is needed`,
          toTarget,
        );
      // A question ends in the feed, never on a card: withdrawn or expired,
      // its released receiver hears it is settled.
      if (
        (withdrawn || (question && expired)) &&
        row.targetId &&
        // The decision as the request ended (releaseAtEnd), not as queued.
        ["once", "standing", "preset"].includes(String(row.decision))
      )
        add(
          row.targetId,
          question ? row.taskId : null,
          change.id,
          question ? "settled" : "withdrawn",
          question
            ? `Question ${change.id} ${withdrawn ? "withdrawn by its asker" : "expired unanswered"} · no more work is needed`
            : "Handoff withdrawn. No work is needed.",
          toTarget,
        );
      // The asker's own final reply needs no outcome back to itself.
      if (
        settled?.side !== "asker" &&
        ((row.answeredAt !== before?.answeredAt && row.answeredAt) ||
          (row.fallbackAt !== before?.fallbackAt && row.fallbackAt) ||
          (row.stoppedAt !== before?.stoppedAt && row.stoppedAt) ||
          entry.op === "request.return")
      ) {
        const batch = keyReviewBatch(row.approval);
        if (batch && typeof row.requesterId === "string") {
          const keys = await keyRequesterStatus(
            db,
            batch,
            row.requesterId,
            new Date(entry.at),
          );
          if (keys && !keys.pending.length) {
            const [sent] = await db
              .select({ cursor: agentSignal.cursor })
              .from(agentSignal)
              .innerJoin(request, eq(request.id, agentSignal.requestId))
              .where(
                and(
                  eq(agentSignal.agentId, row.requesterId),
                  eq(agentSignal.kind, "outcome"),
                  eq(keyBatchRef, batch),
                  sql`${agentSignal.message} like 'Key request %'`,
                ),
              )
              .limit(1);
            if (!sent) {
              // The decision goes to the installation that asked.
              const [asked] = await db
                .select({
                  from: sql<string | null>`${keyLease.context}->>'askedFrom'`,
                })
                .from(keyLease)
                .where(eq(keyLease.batchId, batch))
                .limit(1);
              add(
                row.requesterId,
                row.taskId,
                change.id,
                "outcome",
                `Key request ${batch} decided · read request.wait`,
                {
                  batchKey: batch,
                  keyBatchId: batch,
                  connectionId: asked?.from ?? null,
                },
              );
            }
          }
        } else {
          add(
            row.requesterId,
            row.taskId,
            change.id,
            "outcome",
            withdrawn
              ? "Request withdrawn · read request.wait"
              : entry.op === "request.return"
                ? `Returned: ${row.answer}`
                : `${entry.op} · read request.wait`,
            toAsker,
          );
        }
      }
      if (
        row.targetId &&
        ["once", "standing", "preset"].includes(String(row.decision)) &&
        (before?.targetId !== row.targetId || before?.decision !== row.decision)
      )
        add(
          row.targetId,
          row.taskId,
          change.id,
          "handoff",
          "Handoff released · read request.list",
          toTarget,
        );
    } else if (change.entity === "task") {
      if (row.status === "trash" && before?.status !== "trash")
        await db
          .delete(sessionSubject)
          .where(
            and(
              eq(sessionSubject.subject, change.id),
              isNull(sessionSubject.satisfied),
              inArray(sessionSubject.condition, [
                "approval",
                "answer",
                "unblock",
              ]),
            ),
          );
      if (row.assignmentTakenAt && !before?.assignmentTakenAt)
        add(
          row.assignedBy ?? row.creatorId,
          change.id,
          null,
          "takeover",
          `Task ${row.num} taken over by ${entry.actorId} · read task.get`,
        );
      if (row.assigneeId !== before?.assigneeId && row.assigneeId)
        add(
          row.assigneeId,
          change.id,
          null,
          "assignment",
          "Assigned · read task.get and the Stand",
        );
      const cause = `task:${change.id}`;
      const closed =
        before &&
        before.status !== row.status &&
        (row.status === "done" || row.status === "trash");
      if (closed) {
        // Everyone whose open task this one blocks hears it, once.
        const waiting = await db
          .select({ id: task.id, num: task.num, assigneeId: task.assigneeId })
          .from(taskLink)
          .innerJoin(task, eq(task.id, taskLink.toId))
          .where(
            and(
              eq(taskLink.fromId, change.id),
              eq(taskLink.kind, "blocks"),
              notInArray(task.status, ["done", "trash"]),
            ),
          )
          .orderBy(asc(task.num));
        // About the blocked task only: the reader looks there for what is
        // left, and learns nothing of the blocker itself.
        for (const item of waiting)
          add(
            item.assigneeId,
            item.id,
            null,
            "blocker",
            `A task blocking Z-${item.num} was closed · read task.get Z-${item.num}`,
            { cause: `${cause}:${item.id}`, chained: true },
          );
      }
      const message = `${entry.op} · ${JSON.stringify({ status: row.status, blocker: row.blocker, answer: row.selections ?? row.answer, assigneeId: row.assigneeId })} · read task.get`;
      if (
        sender &&
        sender.kind === "human" &&
        entry.op !== "task.decline" &&
        before &&
        ["assigneeId", "status", "blocker", "answer", "selections"].some(
          (field) =>
            JSON.stringify(before[field]) !== JSON.stringify(row[field]),
        )
      ) {
        for (const recipient of [
          before.assigneeId,
          row.assigneeId,
          row.creatorId,
          row.askedBy,
        ])
          add(recipient, change.id, null, "task", message, { cause });
      } else if (closed && agentSender)
        // Another agent closed it: its creator and asker hear, not its actor.
        for (const recipient of [row.creatorId, row.askedBy])
          add(recipient, change.id, null, "task", message, {
            cause,
            chained: true,
          });
    } else if (change.entity === "key_version") {
      if (before) continue;
      const waiters = await keyWaiters(db, row, entry.at);
      if (!waiters) continue;
      const cause = `key:${waiters.ref}`;
      const message = `${waiters.ref} stored (version ${row.version}) by ${by}`;
      // Only the agent that asked for the key hears, and it passes the key
      // check (mayLearn) first. Nobody else learns of its batch.
      const key = `${waiters.collection}/${row.name}`;
      // Only the installation that asked reads it, including follow-ups.
      for (const lease of waiters.leases)
        add(
          lease.requesterId,
          lease.context.taskId,
          null,
          "key",
          `${message} · read key.status ${lease.batchId}`,
          {
            // One signal per batch: a batch is one filing session.
            cause: `${cause}|${lease.batchId}`,
            key,
            connectionId: lease.context.askedFrom ?? null,
            keyBatchId: lease.batchId,
          },
        );
      for (const item of waiters.handoffs)
        add(
          item.requesterId,
          item.taskId,
          item.id,
          "key",
          `${message} · your hand-over ${item.id} asked for it · read key.get ${waiters.ref}`,
          {
            cause: `${cause}|${item.from ?? ""}`,
            key,
            connectionId: item.from,
          },
        );
    } else if (
      !before &&
      sender &&
      typeof row.taskId === "string" &&
      (sender.kind === "human" ||
        row.kind === "comment" ||
        row.kind === "blocker")
    ) {
      const linked = await db.query.task.findFirst({
        where: eq(task.id, row.taskId),
        columns: { assigneeId: true, creatorId: true, num: true },
      });
      const cause = `comment:${change.id}`;
      // Mentions are stored as Inbox rows for the mentioned actor in the
      // same write; the mentioned agent hears it, whoever wrote it.
      for (const mention of entry.changes)
        if (
          mention.entity === "inbox_item" &&
          !mention.before &&
          mention.after?.kind === "mention" &&
          mention.after.commentId === change.id
        )
          add(
            mention.after.actorId,
            row.taskId,
            null,
            "mention",
            `${by} mentioned you on Z-${linked?.num}: ${shortText(row.body)} · read comment.list Z-${linked?.num}`,
            { cause, chained: true },
          );
      if (entry.op === "task.decline" && sender.kind === "human") {
        const assignment = relevant.find(
          (c) => c.entity === "task" && c.id === row.taskId,
        );
        for (const recipient of [
          linked?.creatorId,
          assignment?.before?.assignedBy,
          assignment?.before?.askedBy,
        ])
          add(recipient, row.taskId, null, "task", String(row.body));
      }
      add(
        linked?.assigneeId,
        row.taskId,
        null,
        "task",
        `${entry.op} · ${String(row.body).slice(0, 500)} · read comment.list`,
        { cause, chained: true },
      );
    }
  }
  const capped: Parameters<typeof recordCappedChain>[2] = [];
  for (const { chained, ...signal } of signals.values()) {
    const chain =
      chained && agentSender && signal.taskId ? signal.taskId : undefined;
    const queued = await queueSignal(db, signal, {
      chain: chain ? { taskId: chain } : undefined,
    });
    if (typeof queued === "object") {
      capped.push({ ...signal, chain, ownerId: queued.capped });
      continue;
    }
    if (
      queued === "queued" &&
      (signal.kind === "task" || signal.kind === "outcome") &&
      signal.taskId
    ) {
      const run = await db.query.agentRun.findFirst({
        where: and(
          eq(agentRun.taskId, signal.taskId),
          eq(agentRun.agentId, signal.agentId),
          eq(agentRun.state, "needs_input"),
          isNull(agentRun.endedAt),
        ),
      });
      if (run) await wakeTaskSession(db, run, new Date(entry.at));
    }
  }
  // One history line per stopped chain (task), naming only its receivers.
  for (const chain of new Set(capped.map((signal) => signal.chain)))
    await recordCappedChain(
      db,
      entry,
      capped.filter((signal) => signal.chain === chain),
      sender,
    );
}

type Chain = { taskId: string } | { requestId: string };
const chainId = (chain: Chain) =>
  "taskId" in chain ? chain.taskId : chain.requestId;

/**
 * The one way a signal is written (rules C and D, and the hop rule): only
 * to an active agent that may learn what it names. An agent-caused signal
 * on a chain (a task, or a request's thread) gets hop = 1 + the highest hop
 * that reached the acting agent on that chain since a person last acted
 * there; a task chain stops at the cap (a thread at threadTurnCap, where
 * the reply itself is refused).
 */
export async function queueSignal(
  db: Db,
  signal: typeof agentSignal.$inferInsert,
  { chain }: { chain?: Chain } = {},
): Promise<"queued" | "dropped" | { capped: string | null }> {
  const agent = await activeRecipient(db, signal.agentId);
  if (
    agent?.kind !== "agent" ||
    !(await mayLearn(db, agent, {
      key: storedKey(signal.key),
      taskId: signal.taskId,
    }))
  )
    return "dropped";
  const at = signal.at ?? new Date().toISOString();
  if (chain && signal.actorId) {
    const id = chainId(chain);
    const since = await lastPersonAct(db, id);
    const [last] = await db
      .select({ hop: sql<number | null>`max(${agentSignal.hop})` })
      .from(agentSignal)
      .where(
        and(
          eq(agentSignal.agentId, signal.actorId),
          "taskId" in chain
            ? and(eq(agentSignal.taskId, id), isNull(agentSignal.requestId))
            : eq(agentSignal.requestId, id),
          gt(agentSignal.hop, 0),
          since ? gte(agentSignal.at, since) : undefined,
        ),
      );
    signal.hop = (last?.hop ?? 0) + 1;
    if (
      "taskId" in chain &&
      (signal.hop > signalHopCap || (await chainStopped(db, id)))
    )
      return { capped: agent.ownerId };
  }
  const [stored] = await db
    .insert(agentSignal)
    .values({ ...signal, at })
    .returning({ cursor: agentSignal.cursor });
  const filedSubject = signal.keyBatchId ?? signal.requestId;
  if (
    filedSubject &&
    ["key", "outcome", "withdrawn", "settled", "request_follow_up"].includes(
      signal.kind,
    )
  )
    await db
      .update(sessionSubject)
      .set({ satisfied: stored.cursor })
      .where(
        and(
          eq(sessionSubject.agentId, signal.agentId),
          eq(sessionSubject.subject, filedSubject),
          eq(sessionSubject.condition, "filed"),
          signal.kind === "request_follow_up"
            ? sql`${sessionSubject.satisfied} is not null`
            : undefined,
        ),
      );
  if (signal.taskId && signal.sourceEventId && signal.kind === "task") {
    const source = await db.query.event.findFirst({
      where: eq(event.id, signal.sourceEventId),
      columns: { changes: true },
    });
    const change = source?.changes.find(
      (c) => c.entity === "task" && c.id === signal.taskId,
    );
    const conditions: string[] = [];
    if (change?.after && change.before) {
      if (change.after.answer && change.after.answer !== change.before.answer)
        conditions.push("answer", "approval");
      if (
        change.after.status !== change.before.status &&
        ["done", "trash"].includes(String(change.after.status))
      )
        conditions.push("approval");
      if (change.before.blocker && !change.after.blocker)
        conditions.push("unblock");
    }
    if (conditions.length)
      await db
        .update(sessionSubject)
        .set({ satisfied: stored.cursor })
        .where(
          and(
            eq(sessionSubject.agentId, signal.agentId),
            eq(sessionSubject.subject, signal.taskId),
            inArray(sessionSubject.condition, conditions),
            isNull(sessionSubject.satisfied),
          ),
        );
  }
  return "queued";
}

/**
 * One line in the owners' history when a chain of agent-caused signals hit
 * the cap, once per chain: a person's next act on the task starts a new one.
 */
/** The latest time a person acted on the task, or did anything on it. */
async function lastPersonAct(db: Db, chain: string) {
  const [last] = await db
    .select({ at: event.at })
    .from(event)
    .innerJoin(actor, eq(actor.id, event.actorId))
    .where(
      and(
        eq(actor.kind, "human"),
        or(
          eq(event.entityId, chain),
          sql`${event.after}->>'taskId' = ${chain}`,
        ),
      ),
    )
    .orderBy(desc(event.at))
    .limit(1);
  return last?.at;
}

/** A chain once capped stays stopped until a person acts on the task. */
async function chainStopped(db: Db, chain: string) {
  const since = await lastPersonAct(db, chain);
  const [stopped] = await db
    .select({ id: event.id })
    .from(event)
    .where(
      and(
        eq(event.op, "signal.capped"),
        eq(event.entityId, chain),
        since ? gt(event.at, since) : undefined,
      ),
    )
    .limit(1);
  return !!stopped;
}

async function recordCappedChain(
  db: Db,
  entry: typeof event.$inferSelect,
  capped: (typeof agentSignal.$inferInsert & {
    chain?: string;
    ownerId?: string | null;
  })[],
  sender: { handle: string; ownerId: string | null } | undefined,
) {
  const chain = capped[0].chain;
  if (!chain || (await chainStopped(db, chain))) return;
  const linked = await db.query.task.findFirst({
    where: eq(task.id, chain),
    columns: { num: true },
  });
  const receivers = await db
    .select({ handle: actor.handle })
    .from(actor)
    .where(
      inArray(
        actor.id,
        capped.map((signal) => signal.agentId),
      ),
    );
  const owners = [
    ...new Set(
      [...capped.map((signal) => signal.ownerId), sender?.ownerId].filter(
        (id): id is string => typeof id === "string",
      ),
    ),
  ];
  await db.insert(event).values({
    at: entry.at,
    actorId: entry.actorId,
    via: entry.via,
    op: "signal.capped",
    entity: "task",
    entityId: chain,
    changes: [],
    summary: `Stopped a chain of ${signalHopCap} agent-caused signals on Z-${linked?.num}: ${sender ? `@${sender.handle}` : "An agent"} would have woken ${receivers.map((r) => `@${r.handle}`).join(", ")} again. A person's next comment or change on the task starts a new chain.`,
    audience: owners,
  });
}
