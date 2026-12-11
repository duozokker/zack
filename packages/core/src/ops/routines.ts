import { and, count, desc, eq, isNull, notInArray, sql } from "drizzle-orm";
import { z } from "zod";
import { areaDisabled, isAreaOn } from "../areas.ts";
import * as s from "../db/schema.ts";
import { conflict, found, validation } from "../errors.ts";
import { Audit } from "../events.ts";
import { defineOp, type OpContext, type RunContext } from "./define.ts";
import { Deletion, dryRun } from "./deletion.ts";
import {
  actorRef,
  checkText,
  getActor,
  getDoc,
  getProject,
  projectRef,
  recordId,
  slug,
  stamp,
  body as taskBody,
  title as taskTitle,
} from "./fields.ts";
import {
  agentWritten,
  authorship,
  changedText,
  getAsset,
  portfolioChangePreview,
  proposePortfolio,
  requireProtectedRemoval,
} from "./portfolio-fields.ts";
import { berlinDay, latestSlot } from "./routine-schedule.ts";
import { createTask } from "./tasks.ts";

const fields = z.strictObject({
  // A routine writes tasks, so its text follows the task's rule (checkText).
  title: taskTitle.regex(/^[^\r\n]+$/).describe("Task title template."),
  body: taskBody.optional().describe("Task body template."),
  project: projectRef,
  assignee: actorRef,
  weight: z
    .enum(s.weight.enumValues)
    .optional()
    .describe("Task weight. Use easy for agent dispatch."),
  time: z
    .string()
    .regex(/^(?:[01]\d|2[0-3]):[0-5]\d$/)
    .describe("Berlin wall time (HH:mm)."),
  weekdays: z
    .array(z.number().int().min(1).max(7))
    .min(1)
    .max(7)
    .refine(
      (days) => new Set(days).size === days.length,
      "Choose each weekday once.",
    )
    .optional()
    .describe("ISO weekdays 1 (Mon) to 7 (Sun). Default daily."),
  everyWeeks: z
    .number()
    .int()
    .min(1)
    .max(52)
    .optional()
    .describe("Repeat interval in weeks (default 1)."),
  assetId: recordId
    .nullable()
    .optional()
    .describe("Lever this routine serves."),
  playbookDoc: slug
    .nullable()
    .optional()
    .describe("Wiki playbook slug linked to this routine."),
});
type Routine = typeof s.routine.$inferSelect;

function routineView<T extends Pick<Routine, "assetId">>(
  row: T,
  asse: boolean,
): T {
  return asse ? row : { ...row, assetId: null };
}
export async function getRoutine(ctx: OpContext, id: string) {
  const [row] = await ctx.db
    .select()
    .from(s.routine)
    .where(and(eq(s.routine.id, id), isNull(s.routine.removedAt)));
  return found(row, "Routine");
}
async function checkRoutine(
  ctx: OpContext,
  input: Partial<z.output<typeof fields>>,
  current?: Routine,
) {
  checkText(ctx, "title", input.title);
  checkText(ctx, "body", input.body);
  if (input.assetId && !(await isAreaOn(ctx.db, "asse")))
    throw areaDisabled("asse");
  if (input.assetId && (await getAsset(ctx, input.assetId)).kind !== "hebel")
    validation("A routine can serve a lever.");
  const playbookDoc = input.playbookDoc
    ? await getDoc(ctx, input.playbookDoc)
    : undefined;
  if (playbookDoc && playbookDoc.kind !== "playbook")
    validation("Link a wiki page with kind: playbook.");
  const [project, assignee] = await Promise.all([
    input.project ? getProject(ctx, input.project) : undefined,
    input.assignee
      ? getActor(ctx, input.assignee)
      : current
        ? ctx.db
            .select()
            .from(s.actor)
            .where(eq(s.actor.id, current.assigneeId))
            .then(([row]) => row)
        : undefined,
  ]);
  if (project?.archivedAt) conflict("Choose an active project.");
  if (
    assignee?.kind === "agent" &&
    (input.weight ?? current?.weight ?? "easy") !== "easy"
  )
    validation("An agent routine must create easy tasks.");
  return { project, assignee, playbookDoc };
}
const create = defineOp({
  name: "routine.create",
  summary: "Schedule in Berlin time. Agent-written templates create drafts.",
  kind: "write",
  positional: ["title"],
  input: fields,
  async handler(
    ctx,
    { project: _project, assignee: _assignee, playbookDoc: _pb, ...input },
  ) {
    const { project, assignee, playbookDoc } = await checkRoutine(ctx, {
      ...input,
      project: _project,
      assignee: _assignee,
      playbookDoc: _pb,
    });
    return ctx.audit.insert("routine", {
      ...input,
      projectId: found(project, "Project").id,
      assigneeId: found(assignee, "Assignee").id,
      playbookDocId: playbookDoc?.id ?? null,
      anchor: berlinDay(ctx.now),
      scheduledAfter: stamp(ctx),
      scheduledBy: ctx.actor.id,
      ...authorship(ctx),
      agentTitle: agentWritten(ctx),
      agentBody: agentWritten(ctx) && !!input.body,
    });
  },
});
export function routineSuggestionInput(input: s.Snapshot, changed: string[]) {
  return Object.fromEntries([
    ["id", input.id],
    ...changed.map((key) => {
      const field =
        key === "projectId"
          ? "project"
          : key === "assigneeId"
            ? "assignee"
            : key;
      return [field, input[field]];
    }),
  ]);
}

export const routineUpdate = defineOp({
  name: "routine.update",
  summary:
    "Edit a routine. Agent edits to another actor’s routine need review.",
  kind: "write",
  positional: ["id"],
  input: fields.partial().extend({ id: recordId }),
  async handler(ctx, { id, project, assignee, playbookDoc, ...input }) {
    const row = await getRoutine(ctx, id);
    const asse = await isAreaOn(ctx.db, "asse");
    // A masked link comes back as null in a round-tripped edit.
    if (!asse && input.assetId === null) delete input.assetId;
    const resolved = await checkRoutine(
      ctx,
      { ...input, project, assignee, playbookDoc },
      row,
    );
    const changes = {
      ...input,
      projectId: resolved.project?.id,
      assigneeId: assignee ? resolved.assignee?.id : undefined,
      playbookDocId:
        playbookDoc === undefined
          ? undefined
          : (resolved.playbookDoc?.id ?? null),
    };
    const keys = changedText(row, changes, Object.keys(changes));
    if (!keys.length) return routineView(row, asse);
    if (ctx.actor.kind === "agent" && row.scheduledBy !== ctx.actor.id) {
      const patch = routineSuggestionInput(
        { id, project, assignee, ...input },
        keys,
      );
      return proposePortfolio(ctx, {
        op: "routine.update",
        input: patch,
        base: Object.fromEntries(
          [...keys, "scheduledBy", "textBy"].map((key) => [
            key,
            row[key as keyof Routine],
          ]),
        ),
        title: row.title,
        preview: portfolioChangePreview(patch, "de"),
      });
    }
    const titleChanged = keys.includes("title");
    const bodyChanged = keys.includes("body");
    const agentTitle = titleChanged ? agentWritten(ctx) : row.agentTitle;
    const agentBody = bodyChanged
      ? agentWritten(ctx) && !!input.body
      : row.agentBody;
    const scheduleChanged = keys.some((key) =>
      ["time", "weekdays", "everyWeeks"].includes(key),
    );
    const updated = await ctx.audit.update("routine", row, {
      ...changes,
      ...(titleChanged || bodyChanged
        ? {
            textBy: ctx.actor.id,
            agentWritten: agentTitle || agentBody,
            agentTitle,
            agentBody,
          }
        : {}),
      ...(scheduleChanged
        ? { scheduledAfter: stamp(ctx), anchor: berlinDay(ctx.now) }
        : {}),
      scheduledBy: ctx.actor.id,
    });
    return routineView(updated, asse);
  },
});
function lifecycle<const N extends "routine.pause" | "routine.resume">(
  name: N,
  summary: string,
) {
  return defineOp({
    name,
    summary,
    kind: "write",
    positional: ["id"],
    input: z.strictObject({ id: recordId }),
    async handler(ctx, { id }) {
      const row = await getRoutine(ctx, id);
      requireProtectedRemoval(ctx, { textBy: row.scheduledBy });
      const at = stamp(ctx);
      const updated =
        name === "routine.pause"
          ? row.pausedAt
            ? row
            : await ctx.audit.update("routine", row, { pausedAt: at })
          : row.pausedAt
            ? await ctx.audit.update("routine", row, {
                pausedAt: null,
                scheduledAfter: at,
              })
            : row;
      return routineView(updated, await isAreaOn(ctx.db, "asse"));
    },
  });
}

async function makeRun(
  ctx: RunContext,
  row: Routine,
  scheduledOn: string | null,
) {
  const [[project], [assignee], [open]] = await Promise.all([
    ctx.db.select().from(s.project).where(eq(s.project.id, row.projectId)),
    ctx.db.select().from(s.actor).where(eq(s.actor.id, row.assigneeId)),
    ctx.db
      .select({ id: s.task.id })
      .from(s.routineRun)
      .innerJoin(s.task, eq(s.task.id, s.routineRun.taskId))
      .where(
        and(
          eq(s.routineRun.routineId, row.id),
          notInArray(s.task.status, ["done", "trash"]),
        ),
      )
      .limit(1),
  ]);
  const skipped = open
    ? "previous-open"
    : project.archivedAt || assignee.disabledAt || ctx.actor.disabledAt
      ? "unavailable"
      : null;
  if (skipped)
    return ctx.audit.insert("routine_run", {
      routineId: row.id,
      scheduledOn,
      skipped,
    });
  if (row.agentWritten) ctx.audit.markProposed();
  const task = await createTask(ctx, {
    title: row.title,
    body: row.body,
    project: project.slug,
    assignee: assignee.handle,
    weight: row.weight,
    status: row.agentWritten ? "draft" : "todo",
    playbookDocId: row.playbookDocId,
  });
  const result = await ctx.audit.insert("routine_run", {
    routineId: row.id,
    scheduledOn,
    taskId: task.id,
  });
  return { ...result, task: task.num };
}

export async function sweepRoutines(ctx: RunContext) {
  const rows = await ctx.db
    .select()
    .from(s.routine)
    .where(and(isNull(s.routine.removedAt), isNull(s.routine.pausedAt)));
  for (const row of rows) {
    const scheduledOn = latestSlot(row, ctx.now);
    if (!scheduledOn) continue;
    const [existing] = await ctx.db
      .select({ id: s.routineRun.id })
      .from(s.routineRun)
      .where(
        and(
          eq(s.routineRun.routineId, row.id),
          eq(s.routineRun.scheduledOn, scheduledOn),
        ),
      );
    if (existing) continue;
    const [actor] = await ctx.db
      .select()
      .from(s.actor)
      .where(eq(s.actor.id, row.scheduledBy));
    const audit = new Audit(ctx.db, {
      actorId: actor.id,
      at: stamp(ctx),
      via: "system",
      op: "routine.run",
      proposed: row.agentWritten,
    });
    const result = await makeRun({ ...ctx, actor, audit }, row, scheduledOn);
    await audit.flush(
      `Ran routine ${row.title}.`,
      undefined,
      result.taskId
        ? { entity: "task", id: result.taskId }
        : { entity: "routine_run", id: result.id },
    );
    ctx.audit.events.push(...audit.events);
    ctx.audit.eventIds.push(...audit.eventIds);
  }
}
function routineScope(assetId?: string, active?: boolean) {
  return and(
    isNull(s.routine.removedAt),
    active ? isNull(s.routine.pausedAt) : undefined,
    assetId ? eq(s.routine.assetId, assetId) : undefined,
  );
}
export async function listRoutines(
  ctx: OpContext,
  assetId?: string,
  active?: boolean,
) {
  const asse = await isAreaOn(ctx.db, "asse");
  if (assetId && !asse) throw areaDisabled("asse");
  const rows = await ctx.db
    .select({
      id: s.routine.id,
      title: s.routine.title,
      body: s.routine.body,
      time: s.routine.time,
      weekdays: s.routine.weekdays,
      everyWeeks: s.routine.everyWeeks,
      pausedAt: s.routine.pausedAt,
      assetId: s.routine.assetId,
      weight: s.routine.weight,
      agentWritten: s.routine.agentWritten,
      assignee: s.actor.handle,
      assigneeKind: s.actor.kind,
      project: s.project.slug,
      total: count(s.routineRun.id),
      completed:
        sql<number>`count(${s.task.id}) filter (where ${s.task.status} = 'done')`.mapWith(
          Number,
        ),
      since: sql<string | null>`min(${s.routineRun.createdAt})::text`,
    })
    .from(s.routine)
    .innerJoin(s.actor, eq(s.actor.id, s.routine.assigneeId))
    .innerJoin(s.project, eq(s.project.id, s.routine.projectId))
    .leftJoin(s.routineRun, eq(s.routineRun.routineId, s.routine.id))
    .leftJoin(s.task, eq(s.task.id, s.routineRun.taskId))
    .where(routineScope(assetId, active))
    .groupBy(s.routine.id, s.actor.id, s.project.id)
    .orderBy(s.routine.title, s.routine.id);
  return Promise.all(
    rows.map(async (row) => ({
      ...routineView(row, asse),
      recent: await listRuns(ctx, row.id, 4),
    })),
  );
}
function listRuns(ctx: OpContext, id: string, limit?: number) {
  const evidence = ctx.db
    .select({ body: s.comment.body })
    .from(s.comment)
    .where(
      and(
        eq(s.comment.taskId, s.task.id),
        eq(s.comment.kind, "comment"),
        eq(s.comment.authorId, s.task.assigneeId),
      ),
    )
    .orderBy(desc(s.comment.createdAt), desc(s.comment.id))
    .limit(1);
  const rows = ctx.db
    .select({
      id: s.routineRun.id,
      at: s.routineRun.createdAt,
      scheduledOn: s.routineRun.scheduledOn,
      skipped: s.routineRun.skipped,
      task: s.task.num,
      taskStatus: s.task.status,
      evidence: sql<string | null>`(${evidence})`,
    })
    .from(s.routineRun)
    .leftJoin(s.task, eq(s.task.id, s.routineRun.taskId))
    .where(eq(s.routineRun.routineId, id))
    .orderBy(desc(s.routineRun.createdAt), desc(s.routineRun.id));
  return limit === undefined ? rows : rows.limit(limit);
}
const list = defineOp({
  name: "routine.list",
  summary: "List routines and recent outcomes.",
  kind: "read",
  input: z.strictObject({
    assetId: recordId.optional(),
    active: z.boolean().optional().describe("Only active routines."),
  }),
  async handler(ctx, { assetId, active }) {
    return listRoutines(ctx, assetId, active);
  },
});
const runs = defineOp({
  name: "routine.runs",
  summary: "Read a routine's run history.",
  kind: "read",
  positional: ["id"],
  input: z.strictObject({ id: recordId }),
  async handler(ctx, { id }) {
    return listRuns(ctx, id);
  },
});
const run = defineOp({
  name: "routine.run",
  summary: "Run now even if paused. Skip while its last task remains open.",
  kind: "write",
  positional: ["id"],
  input: z.strictObject({ id: recordId }),
  async handler(ctx, { id }) {
    return makeRun(ctx, await getRoutine(ctx, id), null);
  },
});
const remove = defineOp({
  name: "routine.remove",
  summary:
    "Remove a routine and keep its existing run history. Preview with dryRun.",
  kind: "destructive",
  positional: ["id"],
  input: z.strictObject({ id: recordId, dryRun }),
  async handler(ctx, { id, dryRun }) {
    const row = await getRoutine(ctx, id);
    requireProtectedRemoval(ctx, { textBy: row.scheduledBy });
    const plan = new Deletion(ctx, id, dryRun);
    let result = row;
    plan.add("deleted", "routine", [row.title], async () => {
      result = await ctx.audit.update("routine", row, {
        removedAt: stamp(ctx),
      });
    });
    const runs = await ctx.db.query.routineRun.findMany({
      where: eq(s.routineRun.routineId, id),
      columns: { id: true },
    });
    plan.add(
      "kept",
      "routine_run",
      runs.map(({ id }) => id),
    );
    const preview = await plan.finish("Removed routine.");
    return {
      ...routineView(result, await isAreaOn(ctx.db, "asse")),
      ...preview,
    };
  },
});
export const routineOps = [
  create,
  routineUpdate,
  lifecycle("routine.pause", "Pause a routine."),
  lifecycle("routine.resume", "Resume a routine."),
  remove,
  list,
  runs,
  run,
] as const;
