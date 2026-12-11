import { useSyncExternalStore } from "react";
import type { Project } from "../tasks/model";

export type Placement = "before" | "inside" | "after";
export function planPlacement(
  list: Project[],
  source: Project,
  target: Project | null,
  place: Placement,
) {
  if (!target) {
    return {
      ordered: list.map((p) =>
        p.id === source.id ? { ...p, parentId: null } : p,
      ),
      input: { slug: source.slug, parent: null },
    };
  }
  const parent =
    place === "inside" ? target : list.find((p) => p.id === target.parentId);
  if (
    source.id === target.id ||
    parent?.id === source.id ||
    parent?.parentId ||
    (parent && list.some((p) => p.parentId === source.id))
  )
    return { refused: "webProjects.moveDepth" } as const;
  if (place !== "inside" && target.parentId && !parent)
    return { refused: "webProjects.moveHidden" } as const;
  const siblings = list.filter(
    (p) =>
      p.id !== source.id &&
      p.parentId === (parent?.id ?? null) &&
      p.tier === target.tier,
  );
  const anchor = place === "inside" ? siblings.at(-1) : target;
  const at = anchor ? list.indexOf(anchor) : list.indexOf(target);
  const ordered = [...list];
  const focus =
    source.focus && target.tier !== "produkt" ? { focus: null } : {};
  const moved = {
    ...source,
    ...focus,
    tier: target.tier,
    parentId: parent?.id ?? null,
  };
  ordered.splice(at + (place === "before" ? 0 : 1), 0, moved);
  return {
    ordered: ordered.filter((p) => p !== source),
    input: {
      ...focus,
      slug: source.slug,
      parent: parent?.slug ?? null,
      tier: target.tier,
      ...(anchor
        ? place === "before"
          ? { before: anchor.slug }
          : { after: anchor.slug }
        : { sort: 0 }),
    },
  };
}

let saving: { undoRequested: boolean; done: Promise<void> } | null = null;
const listeners = new Set<() => void>();
function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}
const busy = () => saving !== null;
export const usePlacementBusy = () =>
  useSyncExternalStore(subscribe, busy, () => false);
export const canLiftProject = (id: string) =>
  !id.startsWith("temp-") && !busy();

export function undoWhileSaving() {
  if (!saving) return false;
  saving.undoRequested = true;
  return true;
}

/**
 * One move or inverse at a time: a second move is refused, an inverse (`wait`)
 * takes its turn. Only a successful write can run its deferred undo.
 */
export async function savePlacement(
  write: () => Promise<undefined | (() => void)>,
  wait = false,
) {
  while (wait && saving) await saving.done;
  if (saving) return;
  let finish = () => {};
  const done = new Promise<void>((resolve) => {
    finish = resolve;
  });
  const current = { undoRequested: false, done };
  saving = current;
  let undoSaved: (() => void) | undefined;
  try {
    for (const listener of listeners) listener();
    undoSaved = await write();
  } finally {
    saving = null;
    finish();
    for (const listener of listeners) listener();
  }
  if (current.undoRequested) undoSaved?.();
}
