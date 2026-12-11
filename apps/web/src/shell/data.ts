import { useQuery, useSuspenseQuery } from "@tanstack/react-query";
import { resolveLanguage } from "@zack/i18n";
import { useMemo } from "react";
import { usePileCount } from "../inbox/registry";
import { opQuery } from "../lib/api";
import type { Actor, Project, Tier } from "../tasks/model";
import { projectHues } from "../ui/hue";

/** Queries every page of the shell needs; prefetched by the `_app` loader. */
export const shellQueries = {
  me: opQuery("me", {}),
  actors: opQuery("actor.list", {}),
  projects: opQuery("project.list", {}),
  inbox: opQuery("inbox.list", { includeAllKinds: true }),
};

export function useMe() {
  return useSuspenseQuery(shellQueries.me).data;
}

export function useWorkspaceLanguage() {
  return resolveLanguage({ workspace: useMe().workspaceLanguage });
}

export function useActors() {
  const { data } = useQuery(shellQueries.actors);
  return useMemo(() => {
    const list = data ?? [];
    const byHandle = new Map<string, Actor>(list.map((a) => [a.handle, a]));
    const byId = new Map<string, Actor>(list.map((a) => [a.id, a]));
    return {
      list,
      byHandle,
      byId,
      humans: list.filter((a) => a.kind === "human"),
      agents: list.filter((a) => a.kind === "agent"),
    };
  }, [data]);
}

export type ProjectNode = Project & { children: Project[] };

/**
 * The projects shown at the top level: those without a parent, and those
 * whose parent is not in `list` (archived). The rail and the Projekte page
 * share this rule.
 */
export function rootProjects<P extends Pick<Project, "id" | "parentId">>(
  list: P[],
) {
  const ids = new Set(list.map((p) => p.id));
  return list.filter((p) => !p.parentId || !ids.has(p.parentId));
}

export function useProjects() {
  const { data } = useQuery(shellQueries.projects);
  return useMemo(() => {
    const list = data ?? [];
    const bySlug = new Map<string, Project>(list.map((p) => [p.slug, p]));
    const byId = new Map<string, Project>(list.map((p) => [p.id, p]));
    const tree = (tier: Tier): ProjectNode[] =>
      rootProjects(list)
        .filter((p) => p.tier === tier)
        .map((p) => ({
          ...p,
          children: list.filter((child) => child.parentId === p.id),
        }));
    const hues = projectHues(list);
    /** The bead hue of a project; a subproject wears a shade of its parent's. */
    const hue = (slug: string) => {
      const project = bySlug.get(slug);
      return project ? hues.get(project.id) : undefined;
    };
    return { list, bySlug, byId, tree, hue };
  }, [data]);
}

/** Cards waiting in the Inbox: what the stack counts, not raw rows. */
export function useInboxCount() {
  const { data } = useQuery(shellQueries.inbox);
  return usePileCount(data ?? []);
}
