import { randomUUID } from "node:crypto";
import { posix, win32 } from "node:path";
import { type Language, t } from "@zack/i18n";
import {
  and,
  count,
  desc,
  eq,
  gt,
  gte,
  isNotNull,
  isNull,
  lte,
  or,
  sql,
} from "drizzle-orm";
import { z } from "zod";
import {
  latestSignal,
  resumeReadable,
  wakeTaskSession,
} from "../agent-signals.ts";
import * as s from "../db/schema.ts";
import { conflict, forbidden, found, validation } from "../errors.ts";
import { resolvedWorkspaceLanguage } from "../language.ts";
import {
  publicRun,
  runForReader,
  runHandoffId,
  runHandoffs,
  runOutputReaders,
} from "../run-fields.ts";
import { fieldLimits } from "../text-limits.ts";
import { defineOp, type RunContext } from "./define.ts";
import {
  assignmentScope,
  instructionsForDispatch,
  readyTask,
} from "./dispatch-policy.ts";
import {
  addComment,
  checkText,
  getTask,
  human,
  limit,
  notify,
  projectRef,
  recordId,
  reviewers,
  stamp,
  type Task,
  taskRef,
} from "./fields.ts";
import { handoffRunRequest, workRequestFor } from "./handoff-work.ts";
import { keyBatchRef, keyReviewBatch } from "./request-access.ts";
import { effectiveActionMode } from "./request-policy.ts";
import { requestText } from "./request-text.ts";
import {
  authorizeActionDispatch,
  finishHandoffWork,
  offerRecovery,
} from "./requests.ts";
import { requireStand, writeTaskStand } from "./task-stand.ts";
import { createTask, transition } from "./tasks.ts";
import {
  acceptsWork,
  harnessName,
  ownWorker,
  shortLine,
  workerById,
  workerTtl,
} from "./workers.ts";

type Run = typeof s.agentRun.$inferSelect;
const leaseMs = 120_000;
const lease = (ctx: RunContext, deadline: string, managed = false) =>
  new Date(
    Math.min(
      ctx.now.getTime() + (managed ? workerTtl : leaseMs),
      Date.parse(deadline),
    ),
  ).toISOString();
const leaseExpired = (ctx: RunContext, run: Run) =>
  Date.parse(run.leaseUntil) <= ctx.now.getTime();
const live = (ctx: RunContext, run: Run) =>
  run.state === "running" && !leaseExpired(ctx, run);
const waiting = and(
  eq(s.agentRun.state, "needs_input"),
  isNull(s.agentRun.endedAt),
);
export const activeManagedRun = (ctx: RunContext) =>
  and(
    isNotNull(s.agentRun.workerId),
    or(
      and(
        eq(s.agentRun.state, "running"),
        gt(s.agentRun.leaseUntil, stamp(ctx)),
      ),
      waiting,
    ),
  );
export const activeRun = (ctx: RunContext) =>
  or(
    and(
      isNull(s.agentRun.workerId),
      eq(s.agentRun.state, "running"),
      or(eq(s.agentRun.executor, "t3"), gt(s.agentRun.leaseUntil, stamp(ctx))),
    ),
    activeManagedRun(ctx),
  );
const runnerName = shortLine(120);
const managedT3 = (run: Run) => !!run.workerId && run.executor === "t3";
const suspendedT3 = (run: Run) =>
  managedT3(run) &&
  !run.endedAt &&
  (run.state === "needs_input" ||
    (run.state === "running" &&
      !run.launchedAt &&
      !!run.externalRef &&
      !!run.resumeAnswer));
const clean = (task: Task, agentId: string) =>
  task.assigneeId === agentId &&
  task.weight === "easy" &&
  !task.blocker &&
  (!task.options?.length || !!task.answer);
const stillAssigned = (task: Task, run: Run) =>
  task.status === "doing" && clean(task, run.agentId);
async function scopeChanged(ctx: RunContext, task: Task, run: Run) {
  if (!run.scopeEventId || task.assigneeId !== run.agentId) return true;
  const assignment = await assignmentScope(ctx, task, run.id);
  return (
    (!assignment.human && !assignment.handoff) ||
    assignment.scope !== run.scopeEventId
  );
}

async function runLanguage(ctx: RunContext, _run?: Run): Promise<Language> {
  return resolvedWorkspaceLanguage(ctx.db);
}

const uncertaintyFor = (language: Language) =>
  t(language, "serverErrors.runLostConnection");

function handoffBlocker(language: Language, id: string, cancelled = false) {
  return t(
    language,
    cancelled
      ? "serverErrors.runHandoffCancelled"
      : "serverErrors.runHandoffBlocked",
    { id },
  );
}

async function recordUncertainty(
  ctx: RunContext,
  task: Task,
  run: Run,
  uncertainty: string,
) {
  if (!run.workerId || !run.launchedAt || task.uncertainRunId) return task;
  return ctx.audit.update("task", task, {
    uncertainRunId: run.id,
    blocker: task.blocker ?? uncertainty,
  });
}

const withLeaseTime = (ctx: RunContext, run: Run) => ({
  ...run,
  leaseRemainingMs: Math.max(0, Date.parse(run.leaseUntil) - ctx.now.getTime()),
});

async function loseChangedRun(
  ctx: RunContext,
  task: Task,
  run: Run,
  deferred = false,
) {
  const language = await runLanguage(ctx, run);
  const message = t(language, "serverErrors.runScopeChanged");
  if (!deferred)
    await recordUncertainty(ctx, task, run, uncertaintyFor(language));
  await addComment(ctx, task, { body: message });
  return ctx.audit.update("agent_run", run, {
    state: "lost",
    launchedAt: deferred ? null : undefined,
    resumeAnswer: null,
    summary: message,
    endedAt: stamp(ctx),
  });
}

const byRun = z.strictObject({ id: recordId });
const runnerInput = byRun.extend({ runner: runnerName });
const turnInput = runnerInput.extend({ turnLeaseId: recordId.optional() });
function requireTurn(run: Run, id?: string) {
  if (run.workerId && (!id || id !== run.turnLeaseId))
    conflict("This turn lease was replaced or has ended.");
}

async function getRun(ctx: RunContext, id: string) {
  const [run] = await ctx.db
    .select()
    .from(s.agentRun)
    .where(eq(s.agentRun.id, id));
  return found(run, "Run");
}

async function taskForRun(ctx: RunContext, run: Run) {
  const [task] = await ctx.db
    .select()
    .from(s.task)
    .where(eq(s.task.id, run.taskId));
  return found(task, "Task");
}

function requireRunner(ctx: RunContext, run: Run, runner: string) {
  if (run.agentId !== ctx.actor.id || run.runner !== runner)
    forbidden("This run belongs to another runner.");
}

export async function expireRuns(ctx: RunContext, taskId?: string) {
  const expired = await ctx.db
    .select()
    .from(s.agentRun)
    .where(
      and(
        eq(s.agentRun.state, "running"),
        lte(s.agentRun.leaseUntil, stamp(ctx)),
        taskId ? eq(s.agentRun.taskId, taskId) : undefined,
      ),
    );
  const handoff = await runHandoffs(ctx, expired);
  for (const run of expired) await expireRun(ctx, run, handoff(run).requestId);
}

async function expireRun(
  ctx: RunContext,
  run: Run,
  handoffId: string | undefined,
) {
  let task = await taskForRun(ctx, run);
  const language = await runLanguage(ctx, run);
  if (suspendedT3(run) && run.cancelRequestedAt) {
    await requestRunCancellation(ctx, run);
    await ctx.audit.flush(t(language, "serverErrors.auditRunT3StopConfirm"));
    return;
  }
  if (await scopeChanged(ctx, task, run)) {
    await loseChangedRun(ctx, task, run);
    await ctx.audit.flush(t(language, "serverErrors.auditRunScopeChanged"));
    return;
  }
  if (
    run.workerId &&
    !run.launchedAt &&
    run.resumeAnswer &&
    run.externalRef &&
    !run.cancelRequestedAt &&
    stillAssigned(task, run)
  ) {
    await ctx.audit.update("agent_run", run, {
      state: "needs_input",
    });
    await ctx.audit.flush(t(language, "serverErrors.auditRunAnswerWaiting"));
    return;
  }
  const uncertainty = uncertaintyFor(language);
  const t3 = !run.workerId && run.executor === "t3";
  const uncertain = !!run.workerId && !!run.launchedAt;
  task = await recordUncertainty(
    ctx,
    task,
    run,
    handoffId ? handoffBlocker(language, handoffId) : uncertainty,
  );
  const timedOut = uncertain && Date.parse(run.deadline) <= ctx.now.getTime();
  const cancelled = !!run.cancelRequestedAt;
  const branch = run.checkout
    ? `zack/Z-${task.num}-${run.id.slice(0, 8)}`
    : null;
  const reason = timedOut
    ? t(language, "serverErrors.runTimedOut")
    : t3
      ? t(language, "serverErrors.runT3Timeout", {
          target:
            run.externalRef && !handoffId
              ? t(language, "serverErrors.runT3Thread", {
                  ref: run.externalRef,
                })
              : t(language, "serverErrors.runT3Task", {
                  name: handoffId
                    ? `Z-${task.num}`
                    : `zack/Z-${task.num}-${run.id.slice(0, 8)}`,
                }),
        })
      : cancelled
        ? uncertain
          ? t(language, "serverErrors.runStopUnconfirmed")
          : t(language, "serverErrors.runCancelledOffline")
        : t(language, "serverErrors.runLostOffline");
  const detail =
    uncertain && !timedOut && !cancelled
      ? t(language, "serverErrors.runCheckLastState", { reason })
      : reason;
  const message =
    branch && !(t3 && handoffId) ? `${detail} Branch · ${branch}` : detail;
  const ended = await ctx.audit.update("agent_run", run, {
    branch,
    state:
      t3 || timedOut
        ? "blocked"
        : cancelled && !uncertain
          ? "cancelled"
          : "lost",
    resumeAnswer: null,
    endedAt: stamp(ctx),
    summary: message,
  });
  if (task.status === "doing" && task.assigneeId === run.agentId) {
    const queued = await transition(ctx, task, "todo");
    if (!cancelled && (uncertain || !run.workerId)) {
      const previousRun = {
        id: run.id,
        branch,
        state: ended.state,
        summary: message,
        projectId: task.projectId,
      };
      const blocked = await ctx.audit.update("task", queued, {
        previousRun,
        blocker:
          task.blocker &&
          task.blocker !== uncertainty &&
          task.blocker !== uncertaintyFor("de") &&
          task.blocker !== uncertaintyFor("en") &&
          (!handoffId || task.blocker !== handoffBlocker(language, handoffId))
            ? task.blocker
            : message,
        uncertainRunId: run.id,
      });
      await offerRecovery(
        ctx,
        blocked,
        run,
        handoffId ? { requestId: handoffId, status: message } : undefined,
      );
    } else if (t3 || cancelled || timedOut || uncertain)
      await ctx.audit.update("task", queued, {
        blocker:
          task.blocker ??
          (uncertain && !timedOut && !cancelled ? uncertainty : message),
      });
  }
  await addComment(ctx, task, { body: message });
  await ctx.audit.flush(message);
}

async function checkCapacity(
  ctx: RunContext,
  workerId: string,
  checkDailyCap = true,
) {
  const worker = await ownWorker(ctx, workerId);
  if (!acceptsWork(ctx, worker)) conflict("This worker is offline or paused.");
  const [active] = await ctx.db
    .select({ total: count() })
    .from(s.agentRun)
    .where(
      and(
        eq(s.agentRun.workerId, workerId),
        eq(s.agentRun.state, "running"),
        gt(s.agentRun.leaseUntil, stamp(ctx)),
      ),
    );
  if (active.total >= worker.concurrency)
    conflict(
      `This worker runs ${worker.concurrency} task(s) at a time, and all are busy.`,
    );
  if (checkDailyCap) {
    const [day] = await ctx.db
      .select({ total: count() })
      .from(s.agentRun)
      .where(
        and(
          eq(s.agentRun.workerId, workerId),
          gte(s.agentRun.createdAt, `${stamp(ctx).slice(0, 10)}T00:00:00Z`),
        ),
      );
    if (day.total >= worker.dailyCap)
      conflict(
        `This worker has started its ${worker.dailyCap} runs for this UTC day. It can start more after 00:00 UTC.`,
      );
  }
  return worker;
}

const checkout = {
  repo: z
    .string()
    .max(4096)
    .refine(
      (path) => posix.isAbsolute(path) || win32.isAbsolute(path),
      "Use the absolute repository path.",
    ),
  baseCommit: z.string().regex(/^(?:[0-9a-f]{40}|[0-9a-f]{64})$/),
};

const runInput = z.strictObject({
  task: taskRef,
  previousRunId: recordId
    .optional()
    .describe("Lost run whose branch tip supplies the base commit."),
  project: projectRef
    .optional()
    .describe("Expected project slug. Omit for a projectless task."),
  executor: harnessName,
  runner: runnerName,
  workerId: recordId.optional(),
  minutes: z.number().int().min(1).max(45).default(45),
  broaderPermissions: z.boolean().default(false),
  repo: checkout.repo.optional(),
  baseCommit: checkout.baseCommit.optional(),
});

async function prepareDispatch(
  ctx: RunContext,
  task: Task,
  input: z.output<typeof runInput>,
) {
  if (ctx.actor.kind !== "agent") forbidden("An agent token is required.");
  const [eligible] = await ctx.db
    .select({ project: s.project.slug })
    .from(s.task)
    .leftJoin(s.project, eq(s.task.projectId, s.project.id))
    .where(and(eq(s.task.id, task.id), readyTask(ctx.actor.id)));
  if (!eligible || (eligible.project ?? undefined) !== input.project)
    conflict(
      "Only assigned, ready easy tasks in the expected project can run.",
    );
  const dispatch = await instructionsForDispatch(ctx, task);
  if (dispatch.rejected === "assignment")
    conflict("A human must assign this task to the agent before it can run.");
  if (dispatch.rejected === "instructions")
    conflict("A human must write instructions before this task can run.");
  if (dispatch.rejected === "owner")
    conflict(
      "This agent only runs work its own person assigned; they can allow other members' work under Agents.",
    );
  const { scope } = dispatch;
  const previous =
    task.previousRun?.projectId === task.projectId ? task.previousRun : null;
  if (previous?.branch && (!input.repo || input.previousRunId !== previous.id))
    conflict("Resolve the previous run branch before continuing this task.");
  const instructions = {
    ...dispatch.instructions,
    ...(previous ? { previousRun: previous } : {}),
  };
  const instructionFields = [
    ...(previous
      ? [{ name: "context-previous-run", value: JSON.stringify(previous) }]
      : []),
    ...(instructions.handoff
      ? [
          {
            name: "context-handoff",
            value: JSON.stringify(instructions.handoff),
          },
        ]
      : []),
    { name: "instruction-title", value: instructions.title ?? "" },
    { name: "instruction-body", value: instructions.body ?? "" },
    { name: "instruction-answer", value: instructions.answer ?? "" },
    ...instructions.comments.map((value, index) => ({
      name: `instruction-comment-${String(index + 1).padStart(2, "0")}`,
      value,
    })),
    ...(instructions.stand
      ? [{ name: "context-stand", value: JSON.stringify(instructions.stand) }]
      : []),
    ...(instructions.edited
      ? [
          {
            name: "context-edited",
            value: JSON.stringify(instructions.edited),
          },
        ]
      : []),
    ...(instructions.clarifications
      ? [
          {
            name: "context-clarifications",
            value: JSON.stringify(instructions.clarifications),
          },
        ]
      : []),
  ];
  const payload = {
    kind: "run-task" as const,
    target: `Z-${task.num}`,
    values: [
      { name: "task-id", value: task.id },
      { name: "project", value: eligible.project ?? "" },
      { name: "assignment", value: scope },
      { name: "executor", value: input.executor },
      { name: "runner", value: input.runner },
      { name: "minutes", value: input.minutes },
      { name: "broader-permissions", value: input.broaderPermissions },
      ...(input.repo && input.baseCommit
        ? [
            { name: "repo", value: input.repo },
            { name: "base-commit", value: input.baseCommit },
          ]
        : []),
      ...instructionFields,
    ],
  };
  return { scope, instructions, payload };
}

/**
 * Run rows leave the server without their pointers into requests and
 * signals (internalRunFields): only run.continue hands out the answer, as
 * `answer`, after resumeReadable checks it again (rule E).
 */
function defineRunOp<
  const N extends string,
  S extends z.ZodObject,
  O extends Pick<Run, "id" | "agentId" | "taskId" | "scopeEventId">,
>(op: Parameters<typeof defineOp<N, S, O>>[0]) {
  return defineOp({
    ...op,
    async handler(ctx, input) {
      return runForReader(ctx, await op.handler(ctx, input));
    },
  });
}

const preview = defineOp({
  name: "run.preview",
  mcp: "code-only",
  summary: "Read the exact action for a runner approval.",
  kind: "read",
  positional: ["task", "executor", "runner"],
  input: runInput.extend(checkout),
  async handler(ctx, input) {
    return (await prepareDispatch(ctx, await getTask(ctx, input.task), input))
      .payload;
  },
});

const start = defineRunOp({
  name: "run.start",
  mcp: "code-only",
  summary: "Claim an eligible assigned task with a worker execution lease.",
  kind: "write",
  positional: ["task", "executor", "runner"],
  input: runInput,
  async prepare(ctx, { task }) {
    if (ctx.actor.kind === "agent")
      await expireRuns(ctx, (await getTask(ctx, task)).id);
  },
  async handler(ctx, input) {
    const {
      task: ref,
      project,
      executor,
      runner,
      workerId,
      minutes,
      repo,
      baseCommit,
    } = input;
    if (ctx.actor.kind !== "agent") forbidden("An agent token is required.");
    if (ctx.actor.workerDelivery)
      conflict(
        "This agent receives assignment notifications instead of runner claims.",
      );
    const task = await getTask(ctx, ref);
    if (task.uncertainRunId)
      conflict(
        "A human must acknowledge the previous run before this task can run.",
      );
    const [active] = await ctx.db
      .select()
      .from(s.agentRun)
      .where(
        and(
          eq(s.agentRun.taskId, task.id),
          or(
            eq(s.agentRun.state, "running"),
            and(waiting, isNotNull(s.agentRun.workerId)),
          ),
        ),
      );
    if (active) conflict("This task already has an active run.");
    await checkHandoffText(ctx, task.id, [runner, executor, repo, baseCommit]);
    const dispatch = await prepareDispatch(ctx, task, input);
    const legacy = s.runExecutor.enumValues.find((name) => name === executor);
    if (workerId) {
      const worker = await checkCapacity(ctx, workerId);
      const target = task.runPreference;
      if (
        runner !== workerId ||
        !worker.harnesses.includes(executor) ||
        (target &&
          (target.harness !== executor ||
            (target.workerId && target.workerId !== workerId)))
      )
        conflict("This task needs a different worker or harness.");
    } else if (!legacy || !project || task.runPreference) {
      conflict("Register a worker for this task.");
    }
    if (
      Boolean(repo) !== Boolean(baseCommit) ||
      (!repo && (await effectiveActionMode(ctx, "run-task")) === "approval")
    )
      conflict(
        "Runner approval requires the repository and base commit. Use run.preview.",
      );
    await authorizeActionDispatch(ctx, dispatch.payload, { taskId: task.id });
    const checkout = repo && baseCommit ? { repo, baseCommit } : null;
    const deadline = new Date(
      ctx.now.getTime() + minutes * 60_000,
    ).toISOString();
    const run = await ctx.audit.insert("agent_run", {
      taskId: task.id,
      agentId: ctx.actor.id,
      executor: legacy ?? "claude",
      workerId,
      harness: workerId ? executor : undefined,
      runner,
      deadline,
      listenAfter: workerId ? await latestSignal(ctx.db, ctx.actor.id) : null,
      scopeEventId: dispatch.scope,
      checkout,
      turnLeaseId: workerId ? randomUUID() : null,
      connectionId: ctx.connectionId ?? null,
      leaseUntil: lease(ctx, deadline, !!workerId),
    });
    await transition(ctx, task, "doing");
    return {
      ...withLeaseTime(ctx, run),
      instructions: dispatch.instructions,
      broaderPermissions: input.broaderPermissions,
    };
  },
});

async function checkHandoffText(
  ctx: RunContext,
  taskId: string,
  fields: (string | undefined)[],
) {
  if (
    fields.some(Boolean) &&
    (await ctx.db.query.request.findFirst({
      where: workRequestFor(taskId),
      columns: { id: true },
    }))
  ) {
    for (const field of fields) if (field) requestText(field);
  }
}

const heartbeat = defineRunOp({
  name: "run.heartbeat",
  mcp: "code-only",
  summary: "Renew a run lease and check for cancellation.",
  kind: "write",
  positional: ["id", "runner"],
  input: turnInput.extend({
    externalRef: shortLine(200).optional(),
    launch: z.boolean().optional(),
    outputTail: z.string().max(2000).optional(),
  }),
  async handler(
    ctx,
    { id, runner, turnLeaseId, externalRef, launch, outputTail },
  ) {
    const run = await getRun(ctx, id);
    requireRunner(ctx, run, runner);
    requireTurn(run, turnLeaseId);
    if (!live(ctx, run)) conflict("The run lease has ended.");
    await checkHandoffText(ctx, run.taskId, [externalRef, outputTail]);
    const task = await taskForRun(ctx, run);
    const cancelRequestedAt =
      run.cancelRequestedAt ??
      ((run.workerId &&
        (await workerById(ctx, run.workerId)).state !== "ready") ||
      !stillAssigned(task, run) ||
      (await scopeChanged(ctx, task, run))
        ? stamp(ctx)
        : null);
    const leaseUntil = lease(ctx, run.deadline, !!run.workerId);
    if (launch && run.launchedAt) conflict("The harness turn already started.");
    const launchedAt = launch && !cancelRequestedAt ? stamp(ctx) : undefined;
    if (launchedAt && run.resumeAnswer && run.waitingRequestId) {
      const rows = await ctx.db.query.request.findMany({
        where: and(
          or(
            eq(s.request.id, run.waitingRequestId),
            eq(keyBatchRef, run.waitingRequestId),
          ),
          eq(s.request.runId, run.id),
          isNull(s.request.wokeAt),
        ),
      });
      for (const row of rows)
        if (
          keyReviewBatch(row.approval) ||
          row.answeredAt ||
          row.fallbackAt ||
          row.question.withdrawal
        )
          await ctx.audit.update("request", row, { wokeAt: launchedAt });
    }
    if (
      launchedAt ||
      cancelRequestedAt !== run.cancelRequestedAt ||
      (externalRef !== undefined && externalRef !== run.externalRef)
    )
      return withLeaseTime(
        ctx,
        await ctx.audit.update("agent_run", run, {
          leaseUntil,
          launchedAt,
          firstLaunchedAt: run.firstLaunchedAt ?? launchedAt,
          outputTail: launchedAt ? null : outputTail,
          cancelRequestedAt,
          externalRef,
        }),
      );
    // A plain renewal is not history: one entry per heartbeat would bury the rest.
    const [renewed] = await ctx.db
      .update(s.agentRun)
      .set({ leaseUntil, outputTail })
      .where(eq(s.agentRun.id, run.id))
      .returning();
    return withLeaseTime(ctx, renewed);
  },
});

const finish = defineRunOp({
  name: "run.finish",
  mcp: "code-only",
  summary: "Record the outcome and send successful work to human review.",
  kind: "write",
  positional: ["id", "runner", "outcome"],
  input: turnInput.extend({
    outcome: z.enum(["done", "blocked", "needs_input", "cancelled"]),
    infrastructureFailure: z
      .enum(["launch", "waiter-lost", "invalid-report"])
      .optional(),
    bullets: z.array(shortLine(120)).max(5).default([]),
    evidence: shortLine(450),
    waitingRequestId: recordId
      .optional()
      .describe("Exact request this managed session is waiting on."),
    branch: shortLine(160).optional(),
    externalRef: shortLine(200).optional(),
    finalMessage: shortLine(600).optional(),
    stopConfirmed: z.boolean().optional(),
    providerRunId: shortLine(200).optional(),
    deferred: z.boolean().optional(),
    outputTail: z.string().max(2000).optional(),
    url: z
      .url({ protocol: /^https?$/ })
      .max(400)
      .optional(),
  }),
  async handler(
    ctx,
    {
      id,
      runner,
      turnLeaseId,
      outcome,
      bullets,
      evidence,
      branch,
      url,
      externalRef,
      finalMessage,
      stopConfirmed,
      providerRunId,
      deferred,
      outputTail,
      infrastructureFailure,
      waitingRequestId,
    },
  ) {
    const run = await getRun(ctx, id);
    requireRunner(ctx, run, runner);
    requireTurn(run, turnLeaseId);
    const handoffId = await runHandoffId(ctx, run);
    if (handoffId) {
      for (const field of [
        ...bullets,
        evidence,
        branch,
        url,
        externalRef,
        finalMessage,
        providerRunId,
        outputTail,
      ]) {
        if (field) requestText(field);
      }
    }
    const followUpLine = /^Follow-up: (.+)$/i;
    const followUps = bullets.flatMap((line) => {
      const detail = followUpLine.exec(line)?.[1].trim();
      return detail ? [detail] : [];
    });
    async function recordHandoffReport(completed = false) {
      if (!handoffId || (!completed && !followUps.length)) return false;
      const work = await handoffRunRequest(ctx, run, handoffId);
      if (!work) return false;
      return finishHandoffWork(
        ctx,
        work,
        bullets.filter((line) => !followUpLine.test(line)),
        evidence,
        run.taskId,
        { completed, followUps },
      );
    }
    if (
      run.state === "needs_input" &&
      suspendedT3(run) &&
      outcome === "cancelled"
    ) {
      if (
        !run.cancelRequestedAt ||
        !stopConfirmed ||
        !providerRunId ||
        providerRunId !== run.providerRunId
      )
        conflict("T3 must confirm that this suspended turn ended.");
      if (
        handoffId &&
        followUps.length &&
        !(await scopeChanged(ctx, await taskForRun(ctx, run), run))
      )
        await recordHandoffReport();
      return finishWaitingCancellation(ctx, run, handoffId, evidence);
    }
    if (run.state !== "running") return run;
    const t3 = !run.workerId && run.executor === "t3";
    if (leaseExpired(ctx, run)) {
      if (!t3) conflict("The run lease has ended.");
      if (outcome !== "blocked") {
        await expireRun(ctx, run, handoffId);
        return getRun(ctx, id);
      }
    }
    if (deferred && (!run.workerId || outcome !== "blocked"))
      validation("Only a worker can defer a turn before starting its harness.");
    // A worker can obtain launch authorization before the final local desktop check.
    // Deferral certifies that no harness received the task or the queued answer.
    const unstarted = deferred || !run.launchedAt;
    let task = await taskForRun(ctx, run);
    const changed = await scopeChanged(ctx, task, run);
    const current = stillAssigned(task, run);
    const cancelled =
      !(t3 && outcome === "blocked") &&
      (!!run.cancelRequestedAt ||
        !current ||
        (run.workerId &&
          (await workerById(ctx, run.workerId)).state !== "ready"));
    const requested = waitingRequestId
      ? await ctx.db.query.request.findFirst({
          where: and(
            or(
              eq(s.request.id, waitingRequestId),
              eq(keyBatchRef, waitingRequestId),
            ),
            eq(s.request.runId, run.id),
            eq(s.request.requesterId, run.agentId),
            eq(s.request.taskId, run.taskId),
          ),
        })
      : null;
    if (
      waitingRequestId &&
      (!requested || outcome !== "needs_input" || !run.workerId)
    )
      validation("Wait for a request from this run only.");
    async function suspend(patch: Partial<Run>) {
      const updated = await ctx.audit.update("agent_run", run, {
        ...patch,
        resumeSignalCursor: null,
        waitingRequestId: waitingRequestId ?? null,
      });
      await wakeTaskSession(ctx.db, updated, ctx.now);
      return updated;
    }
    if (managedT3(run) && outcome === "needs_input") {
      if (!providerRunId || !(externalRef ?? run.externalRef))
        validation("A suspended T3 session needs its thread and turn IDs.");
      return suspend({
        state: "needs_input",
        externalRef,
        providerRunId,
        leaseUntil: stamp(ctx),
        resumeAnswer: null,
        cancelRequestedAt:
          cancelled || changed ? (run.cancelRequestedAt ?? stamp(ctx)) : null,
        summary: evidence,
        finalMessage,
        outputTail,
        evidence,
      });
    }
    if (suspendedT3(run) && (cancelled || changed))
      return requestRunCancellation(ctx, run);
    if (changed) return loseChangedRun(ctx, task, run, deferred);
    if (outcome === "cancelled" && !cancelled)
      validation("Request cancellation before acknowledging it.");
    if (
      infrastructureFailure &&
      ((outcome !== "blocked" && outcome !== "cancelled") ||
        bullets.length ||
        branch ||
        url)
    )
      validation(
        "Infrastructure failure only records a blocked or cancelled run with evidence.",
      );
    if (
      !cancelled &&
      outcome === "blocked" &&
      run.workerId &&
      unstarted &&
      run.resumeAnswer &&
      run.externalRef
    )
      return ctx.audit.update("agent_run", run, {
        state: "needs_input",
        launchedAt: null,
        summary: evidence,
        finalMessage,
        outputTail,
        evidence,
      });

    if (
      !cancelled &&
      outcome === "needs_input" &&
      run.workerId &&
      (externalRef ?? run.externalRef)
    ) {
      return suspend({
        state: "needs_input",
        leaseUntil: stamp(ctx),
        resumeAnswer: null,
        externalRef,
        summary: evidence,
        finalMessage,
        outputTail,
        evidence,
      });
    }

    if (deferred && !cancelled) {
      await recordHandoffReport();
      await transition(ctx, task, "todo");
      return ctx.audit.update("agent_run", run, {
        state: "blocked",
        launchedAt: null,
        summary: evidence,
        evidence,
        endedAt: stamp(ctx),
      });
    }
    if (
      cancelled &&
      run.executor === "t3" &&
      (!run.workerId || (!unstarted && !stopConfirmed))
    )
      conflict(
        "T3 must confirm that the turn stopped before Zack records cancellation.",
      );
    const language = await runLanguage(ctx, run);
    if (!cancelled && !infrastructureFailure) {
      if (
        run.workerId &&
        (!task.stand?.current ||
          task.stand.runId !== run.id ||
          task.stand.by !== ctx.actor.id)
      ) {
        await writeTaskStand(
          ctx,
          task,
          {
            goal: t(language, "serverErrors.runStandGoal", { num: task.num }),
            done: handoffId
              ? t(language, "serverErrors.runHandoffStandDone", {
                  id: handoffId,
                })
              : Array.from(evidence).slice(0, 110).join(""),
            next: t(
              language,
              outcome === "done"
                ? "serverErrors.runStandNextDone"
                : "serverErrors.runStandNextBlocked",
            ),
            where: t(language, "serverErrors.runStandWhere", { id: run.id }),
            open: t(
              language,
              outcome === "done"
                ? "serverErrors.runStandOpenDone"
                : "serverErrors.runStandOpenBlocked",
            ),
          },
          run.id,
        );
        task = await taskForRun(ctx, run);
      }
      requireStand(ctx, task, { runId: run.id });
    }
    const state = cancelled
      ? "cancelled"
      : outcome === "done"
        ? "succeeded"
        : outcome;
    const delivered = await recordHandoffReport(state === "succeeded");
    if (!handoffId && !cancelled && followUps.length) {
      const project = task.projectId
        ? await ctx.db.query.project.findFirst({
            where: eq(s.project.id, task.projectId),
          })
        : undefined;
      for (const detail of followUps) {
        const title = Array.from(
          detail
            .replace(
              /\p{Extended_Pictographic}|\p{Regional_Indicator}|\u20e3/gu,
              "",
            )
            .trim(),
        )
          .slice(0, 100)
          .join("");
        if (title)
          await createTask(ctx, {
            title,
            project: project?.slug,
            side: task.side,
          });
      }
    }
    const report = handoffId
      ? []
      : t3 && state === "blocked" && !bullets.length && !branch && !url
        ? [evidence]
        : [
            ...bullets.map((line) => `- ${line}`),
            `- ${t(language, "runner.reportEvidence", { evidence })}`,
            ...(branch ? [`- Branch: ${branch}`] : []),
            ...(url ? [`- PR: ${url}`] : []),
          ];
    // Use several short comments when the report exceeds one comment's limit.
    let body = "";
    for (const line of report) {
      if (body && Array.from(`${body}\n${line}`).length > 500) {
        checkText(ctx, "comment", body);
        await addComment(ctx, task, { body });
        body = "";
      }
      body = body ? `${body}\n${line}` : line;
    }
    if (body) {
      checkText(ctx, "comment", body);
      await addComment(ctx, task, { body });
    }
    if (state === "succeeded") {
      const review = await transition(ctx, task, "review");
      if (task.previousRun)
        await ctx.audit.update("task", review, { previousRun: null });
      await notify(ctx, review, "approval", await reviewers(ctx, review));
    } else if (current) {
      const queued = await transition(ctx, task, "todo");
      await ctx.audit.update("task", queued, {
        blocker: handoffId
          ? handoffBlocker(language, handoffId, state === "cancelled")
          : cancelled
            ? run.workerId
              ? t(language, "serverErrors.runCancelledCheckState")
              : t(language, "runner.cancelledEvidence", { evidence })
            : evidence,
      });
    }
    return ctx.audit.update("agent_run", run, {
      state,
      resumeAnswer: null,
      summary: delivered ? null : bullets.join("\n") || evidence,
      evidence: delivered ? null : evidence,
      branch,
      url,
      externalRef,
      finalMessage,
      outputTail,
      endedAt: stamp(ctx),
    });
  },
});

const cancel = defineRunOp({
  name: "run.cancel",
  mcp: "code-only",
  summary: "Request cancellation of an active run.",
  kind: "write",
  positional: ["id"],
  input: byRun,
  async handler(ctx, { id }) {
    const run = await getRun(ctx, id);
    if (ctx.actor.kind !== "human" && ctx.actor.id !== run.agentId)
      forbidden("Only a human or the agent running the task can cancel.");
    if (
      !live(ctx, run) &&
      !suspendedT3(run) &&
      !(run.workerId && run.state === "needs_input" && !run.endedAt)
    )
      return run;
    return requestRunCancellation(ctx, run);
  },
});

export async function requestRunCancellation(ctx: RunContext, run: Run) {
  if (suspendedT3(run)) {
    if (run.cancelRequestedAt && run.state === "needs_input") return run;
    return ctx.audit.update("agent_run", run, {
      state: "needs_input",
      cancelRequestedAt: run.cancelRequestedAt ?? stamp(ctx),
    });
  }
  if (run.workerId && run.state === "needs_input" && !run.endedAt)
    return finishWaitingCancellation(ctx, run, await runHandoffId(ctx, run));
  if (run.cancelRequestedAt) return run;
  return ctx.audit.update("agent_run", run, { cancelRequestedAt: stamp(ctx) });
}

async function finishWaitingCancellation(
  ctx: RunContext,
  run: Run,
  handoffId: string | undefined,
  evidence?: string,
) {
  const task = await taskForRun(ctx, run);
  if (stillAssigned(task, run) && !(await scopeChanged(ctx, task, run))) {
    const language = await runLanguage(ctx, run);
    const queued = await transition(ctx, task, "todo");
    await ctx.audit.update("task", queued, {
      blocker: handoffId
        ? handoffBlocker(language, handoffId, true)
        : t(language, "serverErrors.runCancelledCheckState"),
    });
  }
  return ctx.audit.update("agent_run", run, {
    state: "cancelled",
    cancelRequestedAt: run.cancelRequestedAt ?? stamp(ctx),
    endedAt: stamp(ctx),
    resumeAnswer: null,
    evidence,
    summary: evidence,
  });
}

const resume = defineOp({
  name: "run.resume",
  mcp: "code-only",
  summary:
    "Queue an answer for the waiting harness session. Use plain text without credentials.",
  kind: "write",
  positional: ["id", "answer"],
  input: byRun.extend({ answer: shortLine(fieldLimits.runAnswer) }),
  async handler(ctx, { id, answer }) {
    human(ctx);
    const run = await getRun(ctx, id);
    if (
      !run.workerId ||
      run.state !== "needs_input" ||
      run.endedAt ||
      run.cancelRequestedAt ||
      run.resumeAnswer
    )
      conflict("Only a waiting session with no pending answer can resume.");
    if ((await workerById(ctx, run.workerId)).state === "disconnected")
      conflict("The worker that holds this session is disconnected.");
    const task = await taskForRun(ctx, run);
    if (!stillAssigned(task, run) || (await scopeChanged(ctx, task, run)))
      conflict("The task changed after the session started.");
    await checkHandoffText(ctx, run.taskId, [answer]);
    await ctx.audit.update("agent_run", run, {
      resumeAnswer: answer,
      resumeSignalCursor: null,
    });
    return { id, queued: true };
  },
});

const continueRun = defineRunOp({
  name: "run.continue",
  mcp: "code-only",
  summary: "Claim a queued answer and renew the lease on its original session.",
  kind: "write",
  positional: ["id", "runner"],
  input: runnerInput.extend({
    minutes: z.number().int().min(1).max(45).default(45),
  }),
  async handler(ctx, { id, runner, minutes }) {
    const run = await getRun(ctx, id);
    requireRunner(ctx, run, runner);
    if (
      !run.workerId ||
      !run.externalRef ||
      !run.resumeAnswer ||
      !leaseExpired(ctx, run) ||
      run.cancelRequestedAt ||
      run.state !== "needs_input" ||
      run.endedAt
    )
      conflict("There is no answer for this session.");
    await checkCapacity(ctx, run.workerId, false);
    const task = await taskForRun(ctx, run);
    if (!stillAssigned(task, run) || (await scopeChanged(ctx, task, run)))
      return {
        ...withLeaseTime(ctx, await loseChangedRun(ctx, task, run)),
        answer: null,
      };
    // A queued signal's answer is checked again now (rule E): if its subject
    // is no longer readable, the session keeps waiting without it.
    if (!(await resumeReadable(ctx.db, run, ctx.now)))
      return {
        ...withLeaseTime(
          ctx,
          await ctx.audit.update("agent_run", run, {
            resumeAnswer: null,
            resumeSignalCursor: null,
          }),
        ),
        answer: null,
      };
    const deadline = new Date(
      ctx.now.getTime() + minutes * 60_000,
    ).toISOString();
    if (
      run.resumeSignalCursor !== null &&
      run.resumeSignalCursor > (run.listenAfter ?? 0)
    )
      await ctx.db
        .insert(s.runSignalReceipt)
        .select(
          ctx.db
            .select({
              runId: sql<string>`${run.id}::uuid`.as("run_id"),
              cursor: s.agentSignal.cursor,
            })
            .from(s.agentSignal)
            .where(eq(s.agentSignal.cursor, run.resumeSignalCursor)),
        )
        .onConflictDoNothing();
    const resumed = await ctx.audit.update("agent_run", run, {
      state: "running",
      turnLeaseId: randomUUID(),
      launchedAt: null,
      deadline,
      leaseUntil: lease(ctx, deadline, true),
    });
    const signal =
      run.resumeSignalCursor == null
        ? null
        : await ctx.db.query.agentSignal.findFirst({
            where: eq(s.agentSignal.cursor, run.resumeSignalCursor),
            columns: {
              cursor: true,
              kind: true,
              actorId: true,
              taskId: true,
              requestId: true,
              keyBatchId: true,
              key: true,
            },
          });
    return {
      ...withLeaseTime(ctx, resumed),
      answer: run.resumeSignalCursor === null ? run.resumeAnswer : null,
      signal: signal && {
        cursor: signal.cursor,
        kind: signal.kind,
        sender: signal.actorId,
        task: signal.taskId,
        request: signal.requestId,
        batch:
          signal.keyBatchId ??
          (run.waitingRequestId !== signal.requestId
            ? run.waitingRequestId
            : null),
        key: signal.key,
      },
    };
  },
});

const acknowledge = defineOp({
  name: "run.acknowledge",
  mcp: "code-only",
  summary:
    "After checking the previous run's effects, allow its task to be dispatched again.",
  kind: "write",
  positional: ["task", "uncertainRunId"],
  input: z.strictObject({ task: taskRef, uncertainRunId: recordId }),
  async handler(ctx, { task: ref, uncertainRunId }) {
    human(ctx);
    const task = await getTask(ctx, ref);
    if (task.uncertainRunId !== uncertainRunId)
      conflict("The run awaiting acknowledgement has changed.");
    return ctx.audit.update("task", task, {
      uncertainRunId: null,
      blocker:
        task.blocker === uncertaintyFor("en") ||
        task.blocker === uncertaintyFor("de") ||
        task.blocker === task.previousRun?.summary
          ? null
          : undefined,
    });
  },
});

const output = defineOp({
  name: "run.output",
  summary: "Read the latest output lines retained for a run.",
  kind: "read",
  positional: ["id"],
  input: byRun,
  async handler(ctx, { id }) {
    const run = await runForReader(ctx, await getRun(ctx, id));
    return { id, output: run.outputTail };
  },
});

const list = defineOp({
  name: "run.list",
  summary: "List agent runs and their outcomes.",
  kind: "read",
  positional: ["task"],
  input: z.strictObject({
    task: taskRef.optional(),
    active: z.boolean().optional(),
    mine: z.boolean().optional(),
    limit,
  }),
  async handler(ctx, input) {
    const task = input.task ? await getTask(ctx, input.task) : undefined;
    const rows = await ctx.db
      .select({
        id: s.agentRun.id,
        taskId: s.agentRun.taskId,
        agentId: s.agentRun.agentId,
        scopeEventId: s.agentRun.scopeEventId,
        active: sql<boolean>`${activeRun(ctx)}`,
        task: s.task.num,
        title: s.task.title,
        handle: s.actor.handle,
        executor: sql<string>`coalesce(${s.agentRun.harness}, ${s.agentRun.executor}::text)`,
        machine: s.worker.machine,
        workerId: s.agentRun.workerId,
        awaitingAnswer: sql<boolean>`${s.agentRun.state} = 'needs_input' and ${s.agentRun.workerId} is not null and ${s.agentRun.endedAt} is null and ${s.agentRun.resumeAnswer} is null and ${s.agentRun.cancelRequestedAt} is null`,
        finalMessage: s.agentRun.finalMessage,
        hasOutput: sql<boolean>`${s.agentRun.outputTail} is not null`,
        runner: s.agentRun.runner,
        externalRef: s.agentRun.externalRef,
        state: s.agentRun.state,
        startedAt: s.agentRun.createdAt,
        endedAt: s.agentRun.endedAt,
        leaseUntil: s.agentRun.leaseUntil,
        deadline: s.agentRun.deadline,
        cancelRequestedAt: s.agentRun.cancelRequestedAt,
        summary: s.agentRun.summary,
        evidence: s.agentRun.evidence,
        branch: s.agentRun.branch,
        url: s.agentRun.url,
      })
      .from(s.agentRun)
      .innerJoin(s.task, eq(s.task.id, s.agentRun.taskId))
      .innerJoin(s.actor, eq(s.actor.id, s.agentRun.agentId))
      .leftJoin(s.worker, eq(s.worker.id, s.agentRun.workerId))
      .where(
        and(
          task ? eq(s.agentRun.taskId, task.id) : undefined,
          input.mine ? eq(s.agentRun.agentId, ctx.actor.id) : undefined,
          input.active ? activeRun(ctx) : undefined,
        ),
      )
      .orderBy(desc(s.agentRun.createdAt), desc(s.agentRun.id))
      .limit(input.limit ?? 100);
    const mayReadOutput = await runOutputReaders(ctx, rows);
    return rows.map(({ taskId, agentId, scopeEventId, ...row }) =>
      publicRun(row, mayReadOutput({ taskId, agentId, scopeEventId })),
    );
  },
});

export const runOps = [
  preview,
  start,
  heartbeat,
  finish,
  cancel,
  list,
  resume,
  continueRun,
  acknowledge,
  output,
] as const;
