import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  freeSlug,
  sameProjectName,
  slugify as toSlug,
} from "@zack/core/project-identity";
import { useMemo } from "react";
import { revertEvents, useUndo } from "../history/undo";
import { useLanguage, useT } from "../i18n";
import { errorText, op, opKey, opQuery, opWithEvents } from "../lib/api";
import { shellQueries } from "../shell/data";
import type { Project, Side, Status, TaskCard, Tier } from "../tasks/model";
import { toast, undoVisibleToast } from "../ui/Toast";

import {
  canLiftProject,
  type Placement,
  planPlacement,
  savePlacement,
} from "./placement";

/** Every open task (drafts included); used by the graph. */
export const openTasksQuery = opQuery("task.list", { limit: 500 });

const allStatuses: Status[] = [
  "draft",
  "backlog",
  "todo",
  "doing",
  "review",
  "done",
  "trash",
];

/**
 * Task numbers and titles by id, for records that point at a task by its
 * UUID (comments and links in the history).
 */
export const taskIndexQuery = opQuery("task.list", {
  statuses: allStatuses,
  limit: 500,
});
export function useTaskIndex() {
  const { data } = useQuery(taskIndexQuery);
  return useMemo(
    () =>
      new Map<string, Pick<TaskCard, "num" | "title">>(
        (data ?? []).map((task) => [task.id, task]),
      ),
    [data],
  );
}

/** A free slug for `name`; see `@zack/core/project-identity`. */
export function slugify(name: string, taken: Set<string>) {
  return freeSlug(toSlug(name), taken);
}

/** Archived projects, newest first: the archive and the create checks. */
export const archivedProjectsQuery = opQuery("project.list", {
  archivedOnly: true,
  limit: 500,
});

/**
 * The project a new name would collide with: the same name (case and spacing
 * aside) in the same place, top level or under the same parent, whatever its
 * slug. Creating it again would fail; the create line offers to restore or
 * open it instead. Mirrors the server's rule.
 */
export function existingProject(
  name: string,
  projects: Project[],
  parentId: string | null = null,
) {
  const same = projects.filter(
    (p) => (p.parentId ?? null) === parentId && sameProjectName(p.name, name),
  );
  return same.find((p) => !p.archivedAt) ?? same[0];
}

const projectsKey = shellQueries.projects.queryKey;

/** Project writes with optimistic cache updates, rollback and undo. */
export function useProjectActions() {
  const t = useT();
  const language = useLanguage();
  const client = useQueryClient();
  const offerUndo = useUndo();

  return useMemo(() => {
    const snapshot = () => client.getQueryData<Project[]>(projectsKey) ?? [];
    /**
     * Refetches what a project write can change. `tasks`: the write moved
     * tasks between lists (area change: tasks take a new side; archive,
     * restore and their undo: a child's tasks leave or rejoin its parent).
     */
    const settle = (tasks = false) => {
      const list = client.invalidateQueries({ queryKey: projectsKey });
      if (tasks) {
        void client.invalidateQueries({ queryKey: opKey("task.list") });
        void client.invalidateQueries({ queryKey: opKey("task.get") });
      }
      void client.invalidateQueries({
        queryKey: archivedProjectsQuery.queryKey,
      });
      void client.invalidateQueries({ queryKey: opKey("history.list") });
      return list;
    };
    /** Applies `change` to the cached list, runs `write`, rolls back on error. */
    async function optimistic<T>(
      change: (list: Project[]) => Project[],
      write: () => Promise<T>,
      tasks = false,
    ) {
      await client.cancelQueries({ queryKey: projectsKey });
      const before = snapshot();
      client.setQueryData<Project[]>(projectsKey, change(before));
      try {
        return await write();
      } catch (error) {
        client.setQueryData(projectsKey, before);
        throw error;
      } finally {
        settle(tasks);
      }
    }
    const patch =
      (slug: string, values: Partial<Project>) => (list: Project[]) =>
        list.map((p) => (p.slug === slug ? { ...p, ...values } : p));

    return {
      move: (slug: string, targetSlug: string | null, place: Placement) => {
        const list = snapshot();
        const picked = list.find((p) => p.slug === slug);
        if (!picked || !canLiftProject(picked.id)) return;
        const target = list.find((p) => p.slug === targetSlug);
        if (targetSlug !== null && !target) return;
        const plan = planPlacement(list, picked, target ?? null, place);
        if (plan.refused) {
          toast.error(t(plan.refused));
          return;
        }
        return savePlacement(async () => {
          const { events } = await optimistic(
            () => plan.ordered,
            () => opWithEvents("project.update", plan.input),
            !!target && picked.tier !== target.tier,
          );
          if (!events.length) return;
          offerUndo(
            t("webProjects.moved", { name: picked.name }),
            // Its own turn after a move in flight; the list is the server's
            // again before the next move may plan from it.
            () =>
              savePlacement(async () => {
                try {
                  await revertEvents(events);
                } finally {
                  await settle(true);
                }
                return undefined;
              }, true),
          );
          return undoVisibleToast;
        }).catch((error) => toast.error(errorText(error, language)));
      },
      create: (values: { name: string; tier: Tier; parent?: Project }) => {
        const all = [
          ...snapshot(),
          ...(client.getQueryData<Project[]>(archivedProjectsQuery.queryKey) ??
            []),
        ];
        // Only for the optimistic row; the server derives the real slug.
        const slug = slugify(values.name, new Set(all.map((p) => p.slug)));
        const now = new Date().toISOString();
        const temp: Project = {
          id: `temp-${slug}`,
          createdAt: now,
          slug,
          name: values.name,
          tier: values.tier,
          parentId: values.parent?.id ?? null,
          focus: null,
          statusText: null,
          statusAt: null,
          statusBy: null,
          color: null,
          sort: 0,
          archivedAt: null,
          dormantAt: null,
          lastActivityAt: now,
          clientId: null,
          client: null,
          billable: false,
          note: null,
          externalRef: null,
          budgetMinutes: null,
          budgetMonthly: false,
          open: { total: 0, sales: 0, produkt: 0 },
        };
        return optimistic(
          (current) => [...current, temp],
          () =>
            op("project.create", {
              name: values.name,
              tier: values.tier,
              parent: values.parent?.slug,
            }),
        );
      },
      /** Rejects with the server error so the dialog can show it inline. */
      update: (
        project: Project,
        values: Partial<Pick<Project, "name" | "tier" | "color" | "focus">>,
      ) =>
        optimistic(
          patch(project.slug, values),
          () => op("project.update", { slug: project.slug, ...values }),
          values.tier !== undefined && values.tier !== project.tier,
        ),
      setFocus: (project: Project, focus: Side | null) =>
        optimistic(patch(project.slug, { focus }), () =>
          op("project.update", { slug: project.slug, focus }),
        ).catch((error) => toast.error(errorText(error, language))),
      /** Rejects with the server error so the editor can show it inline. */
      setStatus: (project: Project, text: string, actorId: string) =>
        optimistic(
          patch(project.slug, {
            statusText: text,
            statusAt: new Date().toISOString(),
            statusBy: actorId,
          }),
          () => op("project.status", { slug: project.slug, text }),
        ),
      /**
       * Brings an archived project back where it was: in its own area. Undo
       * reverts exactly the event this call wrote; a project that was
       * already active wrote nothing and offers no undo.
       */
      restore: (project: Project) =>
        optimistic(
          (list) => [
            ...list.filter((p) => p.id !== project.id),
            { ...project, archivedAt: null },
          ],
          () => opWithEvents("project.restore", { slug: project.slug }),
          true,
        ).then(
          ({ events }) => {
            if (events.length)
              offerUndo(
                t("webProjects.restored", { name: project.name }),
                async () => {
                  await revertEvents(events);
                  settle(true);
                },
              );
          },
          (error) => {
            toast.error(errorText(error, language));
            throw error;
          },
        ),
      archive: (project: Project) =>
        optimistic(
          (list) => list.filter((p) => p.id !== project.id),
          () => opWithEvents("project.archive", { slug: project.slug }),
          true,
        ).then(
          ({ events }) => {
            if (events.length)
              offerUndo(
                t("webProjects.archivedToast", { name: project.name }),
                async () => {
                  await revertEvents(events);
                  settle(true);
                },
              );
          },
          (error) => toast.error(errorText(error, language)),
        ),
    };
  }, [client, language, offerUndo, t]);
}
