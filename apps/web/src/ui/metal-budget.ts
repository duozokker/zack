import { useEffect, useState, useSyncExternalStore } from "react";
import { useMediaQuery } from "./media";

/**
 * At most three chrome surfaces animate at once (docs/DESIGN.md). Surfaces ask
 * for a slot; the highest priority wins, ties go to whoever asked first.
 * Everything else stays still.
 */
const LIMIT = 3;
let sequence = 0;
let holders: { id: number; priority: number }[] = [];
let granted = new Set<number>();
const listeners = new Set<() => void>();

function recompute() {
  const winners = [...holders]
    .sort((a, b) => b.priority - a.priority || a.id - b.id)
    .slice(0, LIMIT)
    .map((holder) => holder.id);
  granted = new Set(winners);
  for (const listener of listeners) listener();
}
function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function useReducedMotion() {
  return useMediaQuery("(prefers-reduced-motion: reduce)");
}

export function usePageHidden() {
  return useSyncExternalStore(
    (onChange) => {
      document.addEventListener("visibilitychange", onChange);
      return () => document.removeEventListener("visibilitychange", onChange);
    },
    () => document.visibilityState === "hidden",
    () => false,
  );
}

function lowPower() {
  const memory = Number(Reflect.get(navigator, "deviceMemory") ?? 8);
  return (navigator.hardwareConcurrency ?? 8) < 4 || memory < 4;
}

/**
 * Returns `{ animate, paused }` for a metal surface that wants to move.
 * `animate` is false under reduced motion, on low-power devices and when the
 * budget is used up. `paused` is true while the tab is hidden.
 */
export function useMetalMotion(want: boolean, priority = 0) {
  const [id] = useState(() => ++sequence);
  const reduced = useReducedMotion();
  const hidden = usePageHidden();
  const [capable, setCapable] = useState(false);
  useEffect(() => setCapable(!lowPower()), []);
  const active = want && capable && !reduced;
  useEffect(() => {
    if (!active) return;
    holders.push({ id, priority });
    recompute();
    return () => {
      holders = holders.filter((holder) => holder.id !== id);
      recompute();
    };
  }, [active, id, priority]);
  const slot = useSyncExternalStore(
    subscribe,
    () => granted.has(id),
    () => false,
  );
  return { animate: active && slot, paused: hidden };
}
