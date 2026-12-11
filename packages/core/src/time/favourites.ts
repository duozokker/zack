import { and, asc, desc, eq, inArray, isNull } from "drizzle-orm";
import { z } from "zod";
import * as s from "../db/schema.ts";
import { forbidden, found } from "../errors.ts";
import { defineOp, type OpContext } from "../ops/define.ts";
import { actorRef, projectRef, recordId, taskRef } from "../ops/fields.ts";
import { fieldLimits } from "../text-limits.ts";
import { humanActor, settings, subject } from "./access.ts";
import { description, getEntry } from "./entries.ts";
import { placement, requirement } from "./mutations.ts";

const tagsField = z
  .array(z.string().trim().min(1).max(120))
  .max(50)
  .optional()
  .describe("Tags for timers started from this favourite.");

export async function getFavourite(ctx: OpContext, id: string) {
  const [row] = await ctx.db
    .select()
    .from(s.timeFavourite)
    .where(eq(s.timeFavourite.id, id));
  return found(row, "Time favourite");
}

function comboKey(
  projectId: string | null,
  taskId: string | null,
  text: string,
) {
  return JSON.stringify([projectId ?? null, taskId ?? null, text.trim()]);
}

type ProjectView = {
  id: string;
  slug: string;
  name: string;
  billable: boolean;
  tier: (typeof s.tier.enumValues)[number];
  client: { id: string; name: string } | null;
};

/** Area and client for each project, so a capsule can say who the work is for. */
async function projectViews(ctx: OpContext, ids: string[]) {
  const unique = [...new Set(ids)];
  const views = new Map<string, ProjectView>();
  if (!unique.length) return views;
  const rows = await ctx.db
    .select({
      id: s.project.id,
      slug: s.project.slug,
      name: s.project.name,
      billable: s.project.billable,
      tier: s.project.tier,
      clientId: s.client.id,
      clientName: s.client.name,
    })
    .from(s.project)
    .leftJoin(s.client, eq(s.client.id, s.project.clientId))
    .where(inArray(s.project.id, unique));
  for (const row of rows)
    views.set(row.id, {
      id: row.id,
      slug: row.slug,
      name: row.name,
      billable: row.billable,
      tier: row.tier,
      client: row.clientId
        ? { id: row.clientId, name: row.clientName ?? "" }
        : null,
    });
  return views;
}

const listFavourites = defineOp({
  name: "time.favourites",
  mcp: "code-only",
  kind: "read",
  summary:
    "List pinned favourites and recent task/description presets for one-click timer starts.",
  input: z.strictObject({
    actor: actorRef
      .optional()
      .describe("Person handle (defaults to your human identity)."),
    limit: z
      .number()
      .int()
      .min(1)
      .max(20)
      .optional()
      .describe("Maximum recent items to return (default 8)."),
    projectLimit: z
      .number()
      .int()
      .min(0)
      .max(20)
      .optional()
      .describe(
        "Maximum recently tracked projects to return (default 4, last 30 days).",
      ),
  }),
  async handler(ctx, { actor, limit = 8, projectLimit = 4 }) {
    const person = await subject(ctx, actor);
    const [pinnedRows, recentRows] = await Promise.all([
      ctx.db
        .select({
          fav: s.timeFavourite,
          project: {
            id: s.project.id,
            slug: s.project.slug,
            name: s.project.name,
            billable: s.project.billable,
            archivedAt: s.project.archivedAt,
          },
          task: {
            id: s.task.id,
            num: s.task.num,
            title: s.task.title,
            status: s.task.status,
          },
        })
        .from(s.timeFavourite)
        .leftJoin(s.project, eq(s.project.id, s.timeFavourite.projectId))
        .leftJoin(s.task, eq(s.task.id, s.timeFavourite.taskId))
        .where(eq(s.timeFavourite.actorId, person.id))
        .orderBy(asc(s.timeFavourite.sort), asc(s.timeFavourite.createdAt)),
      ctx.db
        .select({
          entry: s.timeEntry,
          project: {
            id: s.project.id,
            slug: s.project.slug,
            name: s.project.name,
            billable: s.project.billable,
            archivedAt: s.project.archivedAt,
          },
          task: {
            id: s.task.id,
            num: s.task.num,
            title: s.task.title,
            status: s.task.status,
          },
        })
        .from(s.timeEntry)
        .leftJoin(s.project, eq(s.project.id, s.timeEntry.projectId))
        .leftJoin(s.task, eq(s.task.id, s.timeEntry.taskId))
        .where(
          and(eq(s.timeEntry.actorId, person.id), isNull(s.project.archivedAt)),
        )
        .orderBy(desc(s.timeEntry.startedAt), desc(s.timeEntry.id))
        .limit(120),
    ]);

    const seen = new Set<string>();
    const favourites = pinnedRows.map(({ fav, project, task }) => {
      seen.add(comboKey(fav.projectId, fav.taskId, fav.description));
      return {
        id: fav.id,
        label: fav.label,
        description: fav.description,
        billable: fav.billable,
        tags: fav.tags,
        sort: fav.sort,
        project: project?.id
          ? {
              id: project.id,
              slug: project.slug,
              name: project.name,
              billable: project.billable,
            }
          : null,
        task:
          task?.id && task.status !== "trash"
            ? { id: task.id, num: task.num, title: task.title }
            : null,
      };
    });

    const recents: {
      entryId: string;
      description: string;
      billable: boolean;
      tags: string[];
      lastUsedAt: string;
      project: {
        id: string;
        slug: string;
        name: string;
        billable: boolean;
      } | null;
      task: { id: string; num: number; title: string } | null;
    }[] = [];

    for (const { entry, project, task } of recentRows) {
      if (recents.length >= limit) break;
      if (project?.archivedAt) continue;
      if (task?.status === "trash") continue;
      const key = comboKey(entry.projectId, entry.taskId, entry.description);
      if (seen.has(key)) continue;
      seen.add(key);
      recents.push({
        entryId: entry.id,
        description: entry.description,
        billable: entry.billable,
        tags: entry.tags,
        lastUsedAt: entry.startedAt,
        project: project?.id
          ? {
              id: project.id,
              slug: project.slug,
              name: project.name,
              billable: project.billable,
            }
          : null,
        task: task?.id
          ? { id: task.id, num: task.num, title: task.title }
          : null,
      });
    }

    const since = ctx.now.getTime() - 30 * 86_400_000;
    const recentProjects: string[] = [];
    for (const { entry, project } of recentRows) {
      if (recentProjects.length >= projectLimit) break;
      if (!project?.id || project.archivedAt) continue;
      if (Date.parse(entry.startedAt) < since) break;
      if (!recentProjects.includes(project.id)) recentProjects.push(project.id);
    }
    const views = await projectViews(ctx, [
      ...favourites.flatMap((item) => item.project?.id ?? []),
      ...recents.flatMap((item) => item.project?.id ?? []),
      ...recentProjects,
    ]);
    const view = <T extends { project: { id: string } | null }>(item: T) => ({
      ...item,
      project: item.project ? (views.get(item.project.id) ?? null) : null,
    });
    return {
      actor: person.handle,
      favourites: favourites.map(view),
      recents: recents.map(view),
      projects: recentProjects.flatMap((id) => views.get(id) ?? []),
    };
  },
});

const saveFavourite = defineOp({
  name: "time.favourite_save",
  mcp: "code-only",
  kind: "write",
  summary:
    "Pin or update a task, project and description as a timer favourite.",
  input: z.strictObject({
    id: recordId.optional().describe("Existing favourite UUID to update."),
    actor: actorRef.optional(),
    from: recordId
      .optional()
      .describe(
        "Copy task, project, description and tags from an existing entry.",
      ),
    task: taskRef.nullable().optional(),
    project: projectRef.nullable().optional(),
    description: description.optional(),
    billable: z.boolean().nullable().optional(),
    tags: tagsField,
    label: z
      .string()
      .trim()
      .max(fieldLimits.favouriteLabel)
      .nullable()
      .optional()
      .describe("Optional short label."),
    sort: z.number().int().min(0).max(1000).optional(),
  }),
  async handler(
    ctx,
    {
      id,
      actor,
      from,
      task,
      project,
      description,
      billable,
      tags,
      label,
      sort,
    },
  ) {
    const person = await subject(ctx, actor, true);
    const config = await settings(ctx);
    const base = from ? await getEntry(ctx, from) : undefined;
    const existing = id ? await getFavourite(ctx, id) : undefined;
    if (existing && existing.actorId !== person.id)
      forbidden("This favourite belongs to another person.");

    const target = await placement(
      ctx,
      project,
      task,
      base ??
        (existing
          ? ({
              projectId: existing.projectId,
              taskId: existing.taskId,
            } as typeof s.timeEntry.$inferSelect)
          : undefined),
    );
    const nextProjectId = target.project?.id ?? null;
    const nextTaskId = target.task?.id ?? null;
    const nextDescription =
      description ?? existing?.description ?? base?.description ?? "";
    const nextBillable =
      billable !== undefined
        ? billable
        : (existing?.billable ?? base?.billable ?? null);
    const nextTags = [...new Set(tags ?? existing?.tags ?? base?.tags ?? [])];
    const nextLabel = label !== undefined ? label : (existing?.label ?? null);

    requirement(config, nextProjectId, nextDescription, false);

    // Deduplicate identical pinned presets for the same person when creating.
    if (!existing) {
      const currentRows = await ctx.db
        .select()
        .from(s.timeFavourite)
        .where(eq(s.timeFavourite.actorId, person.id));
      const key = comboKey(nextProjectId, nextTaskId, nextDescription);
      const duplicate = currentRows.find(
        (row) => comboKey(row.projectId, row.taskId, row.description) === key,
      );
      if (duplicate) {
        return ctx.audit.update("time_favourite", duplicate, {
          billable: nextBillable,
          tags: nextTags,
          label: nextLabel,
          sort: sort ?? duplicate.sort,
        });
      }
      return ctx.audit.insert("time_favourite", {
        actorId: person.id,
        projectId: nextProjectId,
        taskId: nextTaskId,
        description: nextDescription,
        billable: nextBillable,
        tags: nextTags,
        label: nextLabel,
        sort: sort ?? currentRows.length,
      });
    }

    return ctx.audit.update("time_favourite", existing, {
      projectId: nextProjectId,
      taskId: nextTaskId,
      description: nextDescription,
      billable: nextBillable,
      tags: nextTags,
      label: nextLabel,
      sort: sort ?? existing.sort,
    });
  },
});

const deleteFavourite = defineOp({
  name: "time.favourite_delete",
  mcp: "code-only",
  kind: "destructive",
  summary: "Remove a pinned timer favourite.",
  positional: ["id"],
  input: z.strictObject({ id: recordId.describe("Favourite UUID.") }),
  async handler(ctx, { id }) {
    const row = await getFavourite(ctx, id);
    const me = await humanActor(ctx);
    if (row.actorId !== me.id && me.role !== "owner")
      forbidden(
        "Ask the workspace owner to remove another person's favourite.",
      );
    await ctx.audit.remove("time_favourite", row);
    return { id: row.id, deleted: true };
  },
});

export const favouriteOps = [
  listFavourites,
  saveFavourite,
  deleteFavourite,
] as const;
