import { type QueryClient, useQuery } from "@tanstack/react-query";
import { opKey, opQuery } from "../lib/api";
import {
  openStatuses,
  type Project,
  type TaskCard,
  type TaskDetail,
  type TaskFilter,
} from "./model";

/** Open tasks for a filter, as `task.list` returns them (high priority first). */
export function useTasks(filter: TaskFilter) {
  const query = useQuery(opQuery("task.list", filter));
  return { ...query, tasks: query.data ?? [] };
}

export const taskQuery = (num: number) => opQuery("task.get", { id: num });

export function useTask(num: number | undefined) {
  return useQuery({
    ...taskQuery(num ?? 0),
    enabled: num !== undefined && num > 0,
  });
}

/** Does a (possibly optimistically changed) row still belong in a list? */
function matches(
  row: TaskCard,
  filter: TaskFilter,
  me: string,
  projects: Project[],
) {
  const statuses =
    filter.statuses ?? (filter.status ? [filter.status] : openStatuses);
  if (!statuses.includes(row.status)) return false;
  if (filter.mine && row.assignee !== me) return false;
  if (filter.assignee !== undefined && row.assignee !== filter.assignee)
    return false;
  if (filter.project && row.project !== filter.project) {
    if (!filter.subprojects) return false;
    const project = projects.find((p) => p.slug === filter.project);
    const child = projects.find((p) => p.slug === row.project);
    if (!project || child?.parentId !== project.id || child.archivedAt)
      return false;
  }
  if (filter.tier) {
    const project = projects.find((p) => p.slug === row.project);
    if (project?.tier !== filter.tier) return false;
  }
  if (filter.priority && row.priority !== filter.priority) return false;
  if (filter.weight && row.weight !== filter.weight) return false;
  if (filter.tag && !row.tags.includes(filter.tag)) return false;
  if (filter.blocked !== undefined && Boolean(row.blocker) !== filter.blocked)
    return false;
  if (filter.creatorKind && row.creatorKind !== filter.creatorKind)
    return false;
  return true;
}

export type TaskPatch = Partial<
  Pick<
    TaskCard,
    | "status"
    | "assignee"
    | "priority"
    | "weight"
    | "project"
    | "side"
    | "dueOn"
    | "plannedOn"
    | "expiresAt"
    | "blocker"
    | "title"
  >
> & {
  body?: string | null;
  answer?: string | null;
  selections?: string[] | null;
};

/** The latest optimistic patch of each task: only it may be rolled back. */
const patches = new Map<number, number>();

/**
 * Applies a patch to every cached copy of a task: lists drop it when it no
 * longer matches their filter, detail queries are updated in place.
 * Returns a function that takes back this patch while it is the task's
 * latest: its fields, and the rows it removed. After a later patch of the
 * same task it changes nothing and refetches the lists instead.
 */
export function patchTaskCache(
  client: QueryClient,
  num: number,
  patch: TaskPatch,
  me: string,
) {
  const mine = (patches.get(num) ?? 0) + 1;
  patches.set(num, mine);
  const trashedAt = patch.status === "trash" ? new Date().toISOString() : null;
  const projects =
    client.getQueryData<Project[]>(opKey("project.list", {})) ?? [];
  const lists = client.getQueriesData<TaskCard[]>({
    queryKey: opKey("task.list"),
  });
  const detailKey = opKey("task.get", { id: num });
  const detail = client.getQueryData<TaskDetail>(detailKey);
  for (const [key, rows] of lists) {
    if (!rows) continue;
    const filter = (key[2] ?? {}) as TaskFilter;
    client.setQueryData<TaskCard[]>(
      key,
      rows.flatMap((row) => {
        if (row.num !== num) return [row];
        const next = {
          ...row,
          ...patch,
          trashedAt: patch.status ? trashedAt : row.trashedAt,
        };
        return matches(next, filter, me, projects) ? [next] : [];
      }),
    );
  }
  if (detail)
    client.setQueryData<TaskDetail>(detailKey, {
      ...detail,
      ...patch,
      trashedAt: patch.status ? trashedAt : detail.trashedAt,
    });
  // Only the fields this patch changed are taken back: a row or detail that
  // still exists keeps whatever else changed since (a new title).
  const fields = [...Object.keys(patch), "trashedAt"];
  const undo = <T extends object>(now: T, was: T) => ({
    ...now,
    ...Object.fromEntries(
      fields.map((field) => [field, was[field as keyof T]]),
    ),
  });
  return () => {
    if (patches.get(num) !== mine)
      return void client.invalidateQueries({ queryKey: opKey("task.list") });
    for (const [key, rows] of lists) {
      const index = rows?.findIndex((row) => row.num === num) ?? -1;
      const row = rows?.[index];
      if (!rows || !row) continue;
      client.setQueryData<TaskCard[]>(key, (now) => {
        if (!now) return now;
        if (now.some((other) => other.num === num))
          return now.map((other) =>
            other.num === num ? undo(other, row) : other,
          );
        // The patch took it out of this list: back after the row that
        // preceded it, or at its old index.
        const previous = rows[index - 1]?.num;
        const after = now.findIndex((other) => other.num === previous);
        const at = index === 0 ? 0 : after >= 0 ? after + 1 : index;
        return now.toSpliced(Math.min(at, now.length), 0, row);
      });
    }
    if (detail)
      client.setQueryData<TaskDetail>(
        detailKey,
        (now) => now && undo(now, detail),
      );
  };
}
