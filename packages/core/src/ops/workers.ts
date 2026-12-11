import {
  and,
  desc,
  eq,
  inArray,
  isNotNull,
  isNull,
  ne,
  notExists,
  or,
  sql,
} from "drizzle-orm";
import { z } from "zod";
import * as s from "../db/schema.ts";
import { conflict, forbidden, found } from "../errors.ts";
import { workerAudience } from "./agent-machines.ts";
import { defineOp, type RunContext } from "./define.ts";
import {
  dispatchableTask,
  hasRunInstructions,
  runInstructions,
} from "./dispatch-policy.ts";
import {
  actorRef,
  getActor,
  getTask,
  human,
  owner,
  recordId,
  stamp,
  taskRef,
} from "./fields.ts";
import { workerTtl } from "./handoff-work.ts";
import { routeWorkerNeeds } from "./requests.ts";
import { activeManagedRun, activeRun, requestRunCancellation } from "./runs.ts";
import { assignTask, transition } from "./tasks.ts";

export { workerTtl };
export const harnessName = z.string().regex(/^[a-z][a-z0-9-]{0,39}$/);
export const shortLine = (cap: number) =>
  z
    .string()
    .trim()
    .min(1)
    .max(cap)
    .regex(/^[^\r\n\u2028\u2029]+$/);
type Worker = typeof s.worker.$inferSelect;
const online = (ctx: RunContext, worker: Worker) =>
  Date.parse(worker.lastSeen) > ctx.now.getTime() - workerTtl;
const idInput = z.strictObject({ workerId: recordId });
/** JSON with object keys sorted: equal content, equal text. */
const canonical = (value: unknown): string =>
  JSON.stringify(value, (_key, item) =>
    item && typeof item === "object" && !Array.isArray(item)
      ? Object.fromEntries(
          Object.entries(item).sort(([a], [b]) => (a < b ? -1 : 1)),
        )
      : item,
  );

export async function workerById(ctx: RunContext, id: string) {
  const [row] = await ctx.db.select().from(s.worker).where(eq(s.worker.id, id));
  return found(row, "Worker");
}

export async function ownWorker(ctx: RunContext, id: string) {
  const worker = await workerById(ctx, id);
  if (ctx.actor.kind !== "agent" || worker.agentId !== ctx.actor.id)
    forbidden("This worker belongs to another agent.");
  return worker;
}

export function acceptsWork(ctx: RunContext, worker: Worker) {
  return worker.state === "ready" && online(ctx, worker);
}

const pulse = defineOp({
  name: "worker.pulse",
  mcp: "code-only",
  kind: "write",
  summary: "Register or renew a machine for the calling agent.",
  positional: ["workerId", "machine", "platform", "version"],
  input: idInput.extend({
    machine: shortLine(120),
    platform: shortLine(40),
    harnesses: z.array(harnessName).max(25),
    resume: z
      .array(z.enum(["cursor", "gemini", "antigravity"]))
      .max(3)
      .default([]),
    capabilities: z
      .record(
        harnessName,
        z.array(z.string().regex(/^[a-z][a-z0-9:-]{0,39}$/)).max(16),
      )
      .refine((value) => Object.keys(value).length <= 25)
      .default({}),
    version: shortLine(80),
    updateProblems: z
      .array(z.enum(["insecure", "skill", "cli"]))
      .max(3)
      .default([]),
    concurrency: z.number().int().min(1).max(20),
    dailyCap: z.number().int().min(1).max(500),
    allowedDirectories: z.number().int().min(0).max(100),
  }),
  async handler(ctx, { workerId, resume, ...metadata }) {
    metadata.capabilities = Object.fromEntries(
      metadata.harnesses
        .filter((name) => metadata.capabilities[name]?.length)
        .map((name) => [name, metadata.capabilities[name]]),
    );
    if (ctx.actor.kind !== "agent") forbidden("An agent token is required.");
    const [existing] = await ctx.db
      .select()
      .from(s.worker)
      .where(eq(s.worker.id, workerId));
    if (existing && existing.agentId !== ctx.actor.id)
      forbidden("This worker belongs to another agent.");
    // One pulse moves the worker binding. A personal credential releases it.
    const owns = sql`${s.agentConnection.id} is not distinct from ${ctx.connectionId ?? null}::uuid`;
    const hooks = s.agentConnection.hooks;
    const binding = JSON.stringify({ workerId, resume });
    const next = sql`case when ${owns} then ${hooks} || ${binding}::jsonb else ${hooks} - 'workerId' - 'resume' end`;
    await ctx.db
      .update(s.agentConnection)
      .set({ hooks: next })
      .where(
        and(
          eq(s.agentConnection.agentId, ctx.actor.id),
          sql`(${owns} or ${hooks}->>'workerId' = ${workerId}) and ${hooks} <> ${next}`,
        ),
      );
    if (!existing) {
      const registered = await ctx.audit.insert("worker", {
        ...metadata,
        id: workerId,
        agentId: ctx.actor.id,
        onlineSince: stamp(ctx),
        lastSeen: stamp(ctx),
      });
      if (registered.harnesses.length) await routeWorkerNeeds(ctx);
      return registered;
    }
    if (existing.state === "disconnected") return existing;
    const onlineSince = online(ctx, existing)
      ? existing.onlineSince
      : stamp(ctx);
    // Liveness (lastSeen, onlineSince) is the worker row, never history: a
    // pulse every few seconds would bury the audit trail. Only a change to
    // the machine itself is recorded. Postgres returns jsonb keys in its own
    // order, so capabilities are compared by content.
    const changed = Object.entries(metadata).some(
      ([field, value]) =>
        canonical(value) !==
        canonical(existing[field as keyof typeof metadata]),
    );
    const values = { ...metadata, onlineSince, lastSeen: stamp(ctx) };
    if (changed) {
      const updated = await ctx.audit.update("worker", existing, values);
      if (updated.state === "ready" && updated.harnesses.length)
        await routeWorkerNeeds(ctx);
      return updated;
    }
    const [row] = await ctx.db
      .update(s.worker)
      .set({ lastSeen: values.lastSeen, onlineSince })
      .where(eq(s.worker.id, workerId))
      .returning();
    if (row.state === "ready" && row.harnesses.length)
      await routeWorkerNeeds(ctx);
    return row;
  },
});

const list = defineOp({
  name: "worker.list",
  kind: "read",
  summary: "List workers, their availability, limits and current tasks.",
  input: z.strictObject({}),
  async handler(ctx) {
    const rows = await ctx.db
      .select({
        worker: s.worker,
        handle: s.actor.handle,
        ownerId: s.actor.ownerId,
        disabledAt: s.actor.disabledAt,
      })
      .from(s.worker)
      .innerJoin(s.actor, eq(s.actor.id, s.worker.agentId))
      .where(workerAudience(ctx))
      .orderBy(desc(s.worker.lastSeen));
    const active = await ctx.db
      .select({ workerId: s.agentRun.workerId, task: s.task.num })
      .from(s.agentRun)
      .innerJoin(s.task, eq(s.task.id, s.agentRun.taskId))
      .where(activeManagedRun(ctx));
    return rows.map(({ worker, handle, ownerId, disabledAt }) => ({
      ...worker,
      handle,
      online:
        !disabledAt && worker.state !== "disconnected" && online(ctx, worker),
      controls:
        ctx.actor.kind === "human" &&
        (ctx.actor.role === "owner" || ctx.actor.id === ownerId),
      tasks: active
        .filter((run) => run.workerId === worker.id)
        .map((run) => run.task),
    }));
  },
});

const control = defineOp({
  name: "worker.control",
  mcp: "code-only",
  kind: "write",
  summary: "Pause or disconnect a worker, or allow it to take work again.",
  positional: ["workerId", "state"],
  input: idInput.extend({ state: z.enum(["ready", "paused", "disconnected"]) }),
  async handler(ctx, { workerId, state }) {
    human(ctx);
    const worker = await workerById(ctx, workerId);
    const [agent] = await ctx.db
      .select()
      .from(s.actor)
      .where(eq(s.actor.id, worker.agentId));
    if (ctx.actor.role !== "owner" && agent?.ownerId !== ctx.actor.id)
      forbidden("Only the agent's owner can manage this worker.");
    if (worker.state === "disconnected" && state !== "disconnected")
      conflict("Install again with a new worker identity.");
    if (worker.state === state) return worker;
    const updated = await ctx.audit.update("worker", worker, { state });
    if (state !== "ready") {
      const runs = await ctx.db
        .select()
        .from(s.agentRun)
        .where(
          and(
            eq(s.agentRun.workerId, workerId),
            eq(s.agentRun.state, "running"),
            isNull(s.agentRun.cancelRequestedAt),
          ),
        );
      for (const run of runs) await requestRunCancellation(ctx, run);
    }
    if (state === "disconnected") {
      const waiting = await ctx.db
        .select()
        .from(s.agentRun)
        .where(
          and(
            eq(s.agentRun.workerId, workerId),
            eq(s.agentRun.state, "needs_input"),
            isNull(s.agentRun.endedAt),
          ),
        );
      for (const run of waiting) await requestRunCancellation(ctx, run);
    }
    return updated;
  },
});

const queue = defineOp({
  name: "worker.queue",
  mcp: "code-only",
  kind: "read",
  summary: "Find ready tasks and resumable sessions for this machine.",
  positional: ["workerId"],
  input: idInput,
  async handler(ctx, { workerId }) {
    const worker = await ownWorker(ctx, workerId);
    const ready = acceptsWork(ctx, worker) && !ctx.actor.workerDelivery;
    const waiting = await ctx.db
      .select({
        id: s.agentRun.id,
        task: s.task.num,
        harness: sql<string>`coalesce(${s.agentRun.harness}, ${s.agentRun.executor}::text)`,
        cancelRequestedAt: s.agentRun.cancelRequestedAt,
        providerRunId: s.agentRun.providerRunId,
        externalRef: s.agentRun.externalRef,
        turnLeaseId: s.agentRun.turnLeaseId,
        ready: sql<boolean>`${s.agentRun.resumeAnswer} is not null and ${s.agentRun.cancelRequestedAt} is null and ${s.agentRun.leaseUntil} <= ${stamp(ctx)}`,
      })
      .from(s.agentRun)
      .innerJoin(s.task, eq(s.task.id, s.agentRun.taskId))
      .where(
        and(
          eq(s.agentRun.workerId, workerId),
          eq(s.agentRun.state, "needs_input"),
          isNull(s.agentRun.endedAt),
          ready
            ? undefined
            : and(
                eq(s.agentRun.executor, "t3"),
                isNotNull(s.agentRun.cancelRequestedAt),
              ),
        ),
      );
    if (!ready) return { tasks: [], waiting };
    const targetHarness = sql<string>`${s.task.runPreference}->>'harness'`;
    const occupied = ctx.db
      .select({ id: s.agentRun.id })
      .from(s.agentRun)
      .where(and(eq(s.agentRun.taskId, s.task.id), activeRun(ctx)));
    const tasks = await ctx.db
      .select({
        num: s.task.num,
        project: s.project.slug,
        preference: s.task.runPreference,
        previousRun: s.task.previousRun,
      })
      .from(s.task)
      .leftJoin(s.project, eq(s.task.projectId, s.project.id))
      .where(
        and(
          dispatchableTask(ctx.actor.id, ctx.now),
          hasRunInstructions(ctx),
          sql`(${s.task.runPreference}->>'workerId' is null or ${s.task.runPreference}->>'workerId' = ${workerId})`,
          or(isNull(targetHarness), inArray(targetHarness, worker.harnesses)),
          notExists(occupied),
        ),
      )
      .orderBy(desc(s.task.priority), s.task.num)
      .limit(100);
    return { waiting, tasks };
  },
});

const selection = {
  agent: actorRef,
  workerId: recordId.optional(),
  harness: harnessName,
  model: z
    .string()
    .regex(/^[a-zA-Z0-9][a-zA-Z0-9_.:/-]{0,99}$/)
    .optional(),
  effort: harnessName.optional(),
};
const choice = z.strictObject(selection);

async function preference(
  ctx: RunContext,
  { agent: handle, workerId, harness, model, effort }: z.output<typeof choice>,
) {
  const agent = await getActor(ctx, handle);
  if (agent.kind !== "agent") conflict("Choose an agent.");
  if (workerId) {
    const worker = await workerById(ctx, workerId);
    if (
      worker.agentId !== agent.id ||
      !worker.harnesses.includes(harness) ||
      worker.state === "disconnected"
    )
      conflict("Choose a worker that offers this harness.");
  }
  return { agentId: agent.id, workerId, harness, model, effort };
}

async function workspaceDefault(ctx: RunContext) {
  const [entry] = await ctx.db
    .select({ value: s.actor.workspaceRunDefault })
    .from(s.actor)
    .where(
      and(
        eq(s.actor.role, "owner"),
        isNull(s.actor.disabledAt),
        sql`${s.actor.workspaceRunDefault} is not null`,
      ),
    )
    .orderBy(s.actor.createdAt, s.actor.id)
    .limit(1);
  return entry?.value ?? null;
}

const defaults = defineOp({
  name: "worker.defaults",
  mcp: "code-only",
  kind: "read",
  summary: "Read your personal and workspace execution defaults.",
  input: z.strictObject({}),
  async handler(ctx) {
    return {
      personal: ctx.actor.runDefault,
      workspace: await workspaceDefault(ctx),
    };
  },
});

const setDefault = defineOp({
  name: "worker.set-default",
  mcp: "code-only",
  kind: "write",
  summary: "Set or clear a personal or workspace agent and harness default.",
  positional: ["scope"],
  input: z.strictObject({
    scope: z.enum(["personal", "workspace"]),
    selection: choice.nullable(),
  }),
  async handler(ctx, { scope, selection }) {
    human(ctx);
    const value = selection ? await preference(ctx, selection) : null;
    if (scope === "workspace") {
      owner(ctx);
      const others = await ctx.db
        .select()
        .from(s.actor)
        .where(
          and(
            ne(s.actor.id, ctx.actor.id),
            sql`${s.actor.workspaceRunDefault} is not null`,
          ),
        );
      for (const actor of others)
        await ctx.audit.update("actor", actor, { workspaceRunDefault: null });
    }
    await ctx.audit.update(
      "actor",
      ctx.actor,
      scope === "personal"
        ? { runDefault: value }
        : { workspaceRunDefault: value },
    );
    return value;
  },
});

const assign = defineOp({
  name: "worker.assign",
  kind: "write",
  summary: "Send an eligible task to the default agent or a selected worker.",
  positional: ["task"],
  input: z.strictObject({ task: taskRef, selection: choice.optional() }),
  async handler(ctx, input) {
    human(ctx);
    const task = await getTask(ctx, input.task);
    if (
      task.weight !== "easy" ||
      !["todo", "backlog", "doing"].includes(task.status) ||
      task.blocker ||
      (task.options?.length && !task.answer)
    )
      conflict(
        "Choose an open easy task with no blocker or unanswered question.",
      );
    const [active] = await ctx.db
      .select({ id: s.agentRun.id })
      .from(s.agentRun)
      .where(and(eq(s.agentRun.taskId, task.id), activeRun(ctx)))
      .limit(1);
    if (active) conflict("Stop the current run before changing workers.");
    const instructions = await runInstructions(ctx, task);
    if (
      !instructions.title &&
      !instructions.body &&
      !instructions.answer &&
      !instructions.comments.length
    )
      conflict("Add instructions written by a person before dispatching.");
    const selected = input.selection
      ? await preference(ctx, input.selection)
      : (ctx.actor.runDefault ?? (await workspaceDefault(ctx)));
    if (!selected) conflict("Choose an agent under Agents before dispatching.");
    const [agent] = await ctx.db
      .select()
      .from(s.actor)
      .where(and(eq(s.actor.id, selected.agentId), isNull(s.actor.disabledAt)));
    if (agent?.kind !== "agent") conflict("Choose an active agent.");
    if (agent.workFrom === "owner" && agent.ownerId !== ctx.actor.id)
      conflict(
        "This agent only runs work its own person assigned; ask them, or choose another agent.",
      );
    if (selected.workerId) {
      const target = await workerById(ctx, selected.workerId);
      if (target.state === "disconnected")
        conflict("Choose a connected worker.");
    }
    if (task.projectId) {
      const [project] = await ctx.db
        .select({ archivedAt: s.project.archivedAt })
        .from(s.project)
        .where(eq(s.project.id, task.projectId));
      if (project?.archivedAt) conflict("Choose a task in an active project.");
    }
    const assigned = await assignTask.handler(ctx, {
      id: task.num,
      assignee: agent.handle,
    });
    const queued = await transition(ctx, assigned, "todo");
    await ctx.audit.update("task", queued, { runPreference: selected });
    return { task: task.num, preference: selected };
  },
});

const deliverySettings = defineOp({
  name: "worker.delivery-settings",
  mcp: "code-only",
  kind: "read",
  summary: "List assignment delivery settings you can manage.",
  input: z.strictObject({}),
  async handler(ctx) {
    human(ctx);
    return ctx.db
      .select({ agent: s.actor.handle, delivery: s.actor.workerDelivery })
      .from(s.actor)
      .where(
        and(
          eq(s.actor.kind, "agent"),
          isNull(s.actor.disabledAt),
          ctx.actor.role === "owner"
            ? undefined
            : eq(s.actor.ownerId, ctx.actor.id),
        ),
      );
  },
});

const delivery = defineOp({
  name: "worker.delivery",
  mcp: "code-only",
  kind: "write",
  summary:
    "Choose runner, registered webhook or Slack mention delivery for an agent.",
  positional: ["agent", "mode"],
  input: z.strictObject({
    agent: actorRef,
    mode: z.enum(["runner", "webhook", "slack"]),
    destination: shortLine(100).optional(),
    slackUser: shortLine(40).optional(),
  }),
  async handler(ctx, { agent: handle, mode, destination, slackUser }) {
    human(ctx);
    const agent = await getActor(ctx, handle);
    if (agent.kind !== "agent") conflict("Choose an agent.");
    if (ctx.actor.role !== "owner" && ctx.actor.id !== agent.ownerId)
      forbidden("Only the agent's owner can choose delivery.");
    if (mode === "runner") {
      await ctx.audit.update("actor", agent, { workerDelivery: null });
      return { agent: handle, mode };
    }
    const valid =
      mode === "slack"
        ? /^[CG][A-Z0-9]{2,}$/.test(destination ?? "") &&
          /^[UW][A-Z0-9]{2,}$/.test(slackUser ?? "")
        : /^[a-z][a-z0-9-]{0,39}$/.test(destination ?? "");
    if (!destination || !valid)
      conflict(
        "For Slack set a channel ID and a bot user ID. For webhook set a configured destination name.",
      );
    await ctx.audit.update("actor", agent, {
      workerDelivery: {
        mode,
        destination,
        slackUser: mode === "slack" ? slackUser : undefined,
      },
    });
    return { agent: handle, mode, destination };
  },
});

export const workerOps = [
  pulse,
  list,
  control,
  queue,
  defaults,
  setDefault,
  assign,
  deliverySettings,
  delivery,
] as const;
