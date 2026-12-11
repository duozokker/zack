import { useSyncExternalStore } from "react";

/**
 * How the app looks on this device: "glut" is the default "Glut im Glas"
 * (glass over coloured light), "dark" and "light" are plain and flat. Kept
 * in localStorage like the rail, and applied as `data-look` on <html>
 * before first paint (`lookScript`), so the page never flashes the glass.
 */
export type Look = "glut" | "dark" | "light";

export const looks = ["glut", "dark", "light"] as const satisfies Look[];

const KEY = "zack.look";
const listeners = new Set<() => void>();

/** The browser chrome around the app follows the ground colour. */
const themeColors: Record<Look, string> = {
  glut: "#04050b",
  dark: "#191919",
  light: "#ffffff",
};

export const parseLook = (raw: string | null): Look =>
  raw === "dark" || raw === "light" ? raw : "glut";

// Runs in <head> before the body paints; keep it in step with `applyLook`.
export const lookScript = `try{var l=localStorage.getItem("${KEY}");if(l==="dark"||l==="light"){document.documentElement.dataset.look=l;var m=document.querySelector('meta[name="theme-color"]');if(m)m.content=l==="dark"?"${themeColors.dark}":"${themeColors.light}"}}catch(e){}`;

function applyLook(look: Look) {
  const root = document.documentElement;
  if (look === "glut") delete root.dataset.look;
  else root.dataset.look = look;
  document
    .querySelector('meta[name="theme-color"]')
    ?.setAttribute("content", themeColors[look]);
}

function read(): Look {
  if (typeof document === "undefined") return "glut";
  return parseLook(document.documentElement.dataset.look ?? null);
}

export function setLook(look: Look) {
  applyLook(look);
  try {
    if (look === "glut") localStorage.removeItem(KEY);
    else localStorage.setItem(KEY, look);
  } catch {
    // Storage unavailable: the look holds until the tab closes.
  }
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  // Another tab changed the look: follow it.
  const onStorage = (event: StorageEvent) => {
    if (event.key !== KEY && event.key !== null) return;
    applyLook(parseLook(event.newValue));
    listener();
  };
  window.addEventListener("storage", onStorage);
  return () => {
    listeners.delete(listener);
    window.removeEventListener("storage", onStorage);
  };
}

export function useLook() {
  return useSyncExternalStore(subscribe, read, () => "glut" as Look);
}
