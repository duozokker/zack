import { useLocation, useSearch } from "@tanstack/react-router";
import { useEffect, useSyncExternalStore } from "react";
import { useMe, useProjects } from "../shell/data";
import { allNav } from "../shell/nav";
import { useTask } from "../tasks/queries";

export type RecentPlaceInput =
  | { id: string; kind: "page"; to: string; label: string }
  | { id: string; kind: "project"; slug: string; label: string }
  | { id: string; kind: "task"; num: number; label: string }
  | { id: string; kind: "doc"; slug: string; label: string }
  | { id: string; kind: "idea"; ref: string; label: string };

export type RecentPlace = RecentPlaceInput & { at: number };

const MAX_RECENTS = 8;
const keyFor = (handle: string) => `zack.recents.${handle}`;
const listeners = new Set<() => void>();
const cache = new Map<string, RecentPlace[]>();
const empty: RecentPlace[] = [];

function notify() {
  for (const listener of listeners) listener();
}

function readStore(handle: string): RecentPlace[] {
  const hit = cache.get(handle);
  if (hit) return hit;
  try {
    const raw = localStorage.getItem(keyFor(handle));
    if (!raw) {
      cache.set(handle, empty);
      return empty;
    }
    const parsed = JSON.parse(raw);
    if (!Array.isArray(parsed)) {
      cache.set(handle, empty);
      return empty;
    }
    const valid = parsed.filter(
      (item): item is RecentPlace =>
        Boolean(item) &&
        typeof item === "object" &&
        typeof item.id === "string" &&
        typeof item.kind === "string" &&
        typeof item.label === "string",
    );
    cache.set(handle, valid);
    return valid;
  } catch {
    return empty;
  }
}

export function recordRecent(handle: string, entry: RecentPlaceInput) {
  const current = readStore(handle);
  const next: RecentPlace[] = [
    { ...entry, at: Date.now() },
    ...current.filter((item) => item.id !== entry.id),
  ].slice(0, MAX_RECENTS);
  cache.set(handle, next);
  try {
    localStorage.setItem(keyFor(handle), JSON.stringify(next));
  } catch {
    // Ignore storage errors.
  }
  notify();
}

export function useRecents(handle: string): RecentPlace[] {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => readStore(handle),
    () => empty,
  );
}

/**
 * Watches the current route and open task panel and records recently visited
 * destinations so ⌘K opens with where you were just working.
 */
export function useTrackRecents() {
  const me = useMe();
  const projects = useProjects();
  const pathname = useLocation({ select: (location) => location.pathname });
  const { t } = useSearch({ strict: false });
  const task = useTask(t).data;

  useEffect(() => {
    const projectMatch = pathname.match(/^\/projekte\/([^/]+)$/);
    if (projectMatch) {
      const slug = decodeURIComponent(projectMatch[1]);
      const project = projects.bySlug.get(slug);
      if (project) {
        recordRecent(me.handle, {
          id: `project:${slug}`,
          kind: "project",
          slug,
          label: project.name,
        });
      }
      return;
    }
    const docMatch = pathname.match(/^\/wiki\/([^/]+)$/);
    if (docMatch) {
      const slug = decodeURIComponent(docMatch[1]);
      recordRecent(me.handle, {
        id: `doc:${slug}`,
        kind: "doc",
        slug,
        label: slug,
      });
      return;
    }
    const ideaMatch = pathname.match(/^\/ideen\/([^/]+)$/);
    if (ideaMatch) {
      const ref = decodeURIComponent(ideaMatch[1]);
      recordRecent(me.handle, {
        id: `idea:${ref}`,
        kind: "idea",
        ref,
        label: ref,
      });
      return;
    }
    const nav = allNav.find((item) => item.to === pathname);
    if (nav) {
      recordRecent(me.handle, {
        id: `page:${nav.to}`,
        kind: "page",
        to: nav.to,
        label: nav.label,
      });
    }
  }, [me.handle, pathname, projects.bySlug]);

  useEffect(() => {
    if (!task) return;
    recordRecent(me.handle, {
      id: `task:${task.num}`,
      kind: "task",
      num: task.num,
      label: task.title,
    });
  }, [me.handle, task]);
}
