import { z } from "zod";
import { validation } from "../errors.ts";
import { defineOp } from "../ops/define.ts";
import { Deletion, dryRun } from "../ops/deletion.ts";
import {
  getProject,
  getTask,
  projectRef,
  recordId,
  stamp,
  taskRef,
} from "../ops/fields.ts";
import { checkEditable, isTimeOwner, settings } from "./access.ts";
import { checkProjectBudgets } from "./budgets.ts";
import { checkRemovable } from "./deletion.ts";
import { description, getEntry, viewEntries } from "./entries.ts";
import { projectById, requirement } from "./mutations.ts";

const idsField = z
  .array(recordId)
  .min(1)
  .max(500)
  .describe("Time entry UUIDs.");

const tagsField = z
  .array(z.string().trim().min(1).max(120))
  .max(50)
  .optional()
  .describe("Replace tags on every selected entry.");

const bulkUpdate = defineOp({
  name: "time.bulk_update",
  mcp: "code-only",
  kind: "write",
  summary:
    "Update project, task, billable status or description on several time entries as one undoable step.",
  input: z.strictObject({
    ids: idsField,
    project: projectRef.nullable().optional(),
    task: taskRef.nullable().optional(),
    billable: z.boolean().optional().describe("Set billable flag."),
    description: description.optional(),
    tags: tagsField,
  }),
  async handler(ctx, { ids, project, task, billable, description, tags }) {
    if (
      project === undefined &&
      task === undefined &&
      billable === undefined &&
      description === undefined &&
      tags === undefined
    ) {
      validation(
        "Pass at least one field to change (project, task, billable, description or tags).",
      );
    }

    const uniqueIds = [...new Set(ids)];
    const config = await settings(ctx);
    const entries = await Promise.all(uniqueIds.map((id) => getEntry(ctx, id)));

    const resolvedTask =
      task === undefined || task === null ? null : await getTask(ctx, task);
    const resolvedProject =
      project !== undefined
        ? project === null
          ? null
          : await getProject(ctx, project)
        : resolvedTask
          ? await projectById(ctx, resolvedTask.projectId)
          : undefined;

    if (
      resolvedTask &&
      project !== undefined &&
      resolvedTask.projectId !== (resolvedProject?.id ?? null)
    ) {
      validation("Choose the task's project or clear the task.");
    }

    // Validate locks, permissions and consistency across ALL entries before writing any.
    const planned = [];
    for (const entry of entries) {
      await checkEditable(ctx, entry, config);

      const nextTaskId =
        task !== undefined ? (resolvedTask?.id ?? null) : entry.taskId;
      let nextProjectId = entry.projectId;
      let nextProjectObj = resolvedProject;

      if (project !== undefined) {
        nextProjectId = resolvedProject?.id ?? null;
        if (task === undefined && entry.taskId) {
          const existingTask = await ctx.db.query.task.findFirst({
            where: (t, { eq }) => eq(t.id, entry.taskId as string),
            columns: { id: true, projectId: true },
          });
          if (existingTask && existingTask.projectId !== nextProjectId) {
            validation(
              "One or more entries belong to a task in another project. Pass task: null to detach them.",
            );
          }
        }
      } else if (resolvedTask) {
        nextProjectId = resolvedTask.projectId ?? null;
      }

      if (nextProjectObj === undefined && nextProjectId !== entry.projectId) {
        nextProjectObj = await projectById(ctx, nextProjectId);
      }

      const nextDescription =
        description !== undefined ? description : entry.description;
      requirement(config, nextProjectId, nextDescription, !!entry.endedAt);

      const nextBillable =
        billable !== undefined
          ? billable
          : nextProjectId !== entry.projectId
            ? (nextProjectObj?.billable ?? false)
            : entry.billable;

      planned.push({
        entry,
        values: {
          projectId: nextProjectId,
          taskId: nextTaskId,
          description: nextDescription,
          billable: nextBillable,
          ...(tags !== undefined ? { tags: [...new Set(tags)] } : {}),
          cellDate:
            nextProjectId !== entry.projectId || nextTaskId !== entry.taskId
              ? null
              : entry.cellDate,
          updatedAt: stamp(ctx),
        },
      });
    }

    const updated = [];
    const affectedProjects = new Set<string>();
    for (const { entry, values } of planned) {
      const changed = await ctx.audit.update("time_entry", entry, values);
      updated.push(changed);
      if (changed.projectId) affectedProjects.add(changed.projectId);
    }

    if (affectedProjects.size) {
      await checkProjectBudgets(ctx, [...affectedProjects]);
    }

    return {
      count: updated.length,
      entries: await viewEntries(ctx, updated, config, await isTimeOwner(ctx)),
    };
  },
});

const bulkDelete = defineOp({
  name: "time.bulk_delete",
  mcp: "code-only",
  kind: "destructive",
  summary:
    "Delete several time entries as one undoable step, respecting all locks. Preview with dryRun.",
  input: z.strictObject({
    ids: idsField,
    dryRun,
  }),
  async handler(ctx, { ids, dryRun }) {
    const uniqueIds = [...new Set(ids)];
    const entries = await Promise.all(uniqueIds.map((id) => getEntry(ctx, id)));
    // All-or-nothing: the same rules as time.delete, for every entry.
    await checkRemovable(ctx, entries);

    const plan = new Deletion(ctx, entries[0].id, dryRun);
    plan.remove("time_entry", entries);
    return plan.finish(
      `Deleted ${entries.length} time ${entries.length === 1 ? "entry" : "entries"}.`,
    );
  },
});

export const bulkOps = [bulkUpdate, bulkDelete] as const;
