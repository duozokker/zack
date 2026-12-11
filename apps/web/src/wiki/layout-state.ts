import { useSyncExternalStore } from "react";

/**
 * The Seitenbaum sits docked left of the page from 1200 px on (unless the
 * reader hid it); below that it is a drawer.
 */
const wideQuery = "(min-width: 1200px)";
const HIDDEN_KEY = "zack.wiki.treeHidden";

const listeners = new Set<() => void>();
function readHidden() {
  try {
    return localStorage.getItem(HIDDEN_KEY) === "1";
  } catch {
    return false;
  }
}
let hidden: boolean | undefined;

/** True when the window is wide enough for the docked tree. The server assumes it is. */
export function useWide() {
  return useSyncExternalStore(
    (notify) => {
      const query = window.matchMedia(wideQuery);
      query.addEventListener("change", notify);
      return () => query.removeEventListener("change", notify);
    },
    () => window.matchMedia(wideQuery).matches,
    () => true,
  );
}

/** Whether the reader hid the docked tree (remembered per browser). */
export function useTreeHidden() {
  return useSyncExternalStore(
    (notify) => {
      listeners.add(notify);
      return () => listeners.delete(notify);
    },
    () => {
      hidden ??= readHidden();
      return hidden;
    },
    () => false,
  );
}
export function setTreeHidden(next: boolean) {
  hidden = next;
  try {
    localStorage.setItem(HIDDEN_KEY, next ? "1" : "0");
  } catch {
    // Private mode: it is forgotten on reload, nothing else.
  }
  for (const listener of listeners) listener();
}
