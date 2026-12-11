import { and, eq, isNull } from "drizzle-orm";
import * as s from "../db/schema.ts";
import { conflict, validation } from "../errors.ts";
import type { Actor, RunContext } from "../ops/define.ts";
import { getProject, getTask, stamp } from "../ops/fields.ts";
import {
  checkEditable,
  type Entry,
  entryActor,
  humanActor,
  linkedWeek,
  type Project,
  rates,
  type Settings,
  settings,
} from "./access.ts";
import { validateInterval } from "./entries.ts";

export async function activeEntry(ctx: RunContext, actorId: string) {
  const [entry] = await ctx.db
    .select()
    .from(s.timeEntry)
    .where(and(eq(s.timeEntry.actorId, actorId), isNull(s.timeEntry.endedAt)));
  return entry;
}
export async function projectById(ctx: RunContext, id: string | null) {
  if (!id) return null;
  const [project] = await ctx.db
    .select()
    .from(s.project)
    .where(eq(s.project.id, id));
  return project ?? null;
}
export async function placement(
  ctx: RunContext,
  projectRef?: string | null,
  taskRef?: string | number | null,
  base?: Entry,
) {
  const task =
    taskRef === undefined && base?.taskId
      ? await ctx.db.query.task.findFirst({
          where: (t, { eq }) => eq(t.id, base.taskId as string),
        })
      : taskRef == null
        ? null
        : await getTask(ctx, taskRef);
  // A linked existing entry retains its original project unless placement is edited.
  const project =
    projectRef !== undefined
      ? projectRef === null
        ? null
        : await getProject(ctx, projectRef)
      : await projectById(
          ctx,
          taskRef === undefined && base
            ? base.projectId
            : (task?.projectId ?? null),
        );
  if (
    task &&
    (taskRef !== undefined || projectRef !== undefined) &&
    task.projectId !== (project?.id ?? null)
  )
    validation("Choose the task's project or clear the task.");
  return { task, project };
}

/**
 * What an entry needs while it is written. A project is never required here:
 * starting work must not wait for one. `requireProject` is checked when the
 * week is handed in (`time.submit`).
 */
export function requirement(
  config: Settings,
  _projectId: string | null,
  description: string,
  finished: boolean,
) {
  if (config.requireDescription && finished && !description.trim())
    validation("Add a description of the work.");
}
export async function createEntry(
  ctx: RunContext,
  config: Settings,
  person: Actor,
  project: Project | null,
  values: Pick<
    Entry,
    "taskId" | "description" | "startedAt" | "endedAt" | "tags" | "source"
  > &
    Partial<
      Pick<Entry, "billable" | "cellDate" | "recordedManually" | "externalRef">
    >,
) {
  const projectId = project?.id ?? null;
  const interval = {
    ...values,
    actorId: person.id,
    projectId,
    invoiceRef: null,
  };
  validateInterval(ctx, values.startedAt, values.endedAt);
  requirement(config, projectId, values.description, !!values.endedAt);
  await checkEditable(ctx, interval, config);
  const entry = await ctx.audit.insert("time_entry", {
    ...interval,
    ...rates(config, person, project),
    billable: values.billable ?? project?.billable ?? false,
    createdBy: ctx.actor.id,
    updatedAt: stamp(ctx),
    weekId: await linkedWeek(ctx, person.id, values.startedAt),
  });
  return entry;
}

export async function stopEntry(
  ctx: RunContext,
  config: Settings,
  entry: Entry,
  endedAt: string,
  text?: string,
) {
  if (entry.endedAt) conflict("This timer has already stopped.");
  const description = text ?? entry.description;
  validateInterval(ctx, entry.startedAt, endedAt);
  requirement(config, entry.projectId, description, true);
  await checkEditable(ctx, { ...entry, endedAt }, config);
  return ctx.audit.update("time_entry", entry, {
    endedAt,
    description,
    updatedAt: stamp(ctx),
    ...(entry.source === "import"
      ? {}
      : rates(
          config,
          await entryActor(ctx, entry.actorId),
          await projectById(ctx, entry.projectId),
        )),
  });
}

export async function stopTaskTimer(
  ctx: RunContext,
  task: { id: string; title: string },
) {
  const entry = await activeEntry(ctx, (await humanActor(ctx)).id);
  if (entry?.taskId === task.id) {
    const config = await settings(ctx);
    await stopEntry(
      ctx,
      config,
      entry,
      stamp(ctx),
      config.requireDescription && !entry.description.trim()
        ? task.title
        : undefined,
    );
  }
}
