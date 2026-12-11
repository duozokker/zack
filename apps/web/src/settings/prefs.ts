import { useSyncExternalStore } from "react";

/**
 * Per-device preferences without an op behind them. They live in
 * localStorage; when storage is unavailable (private mode, blocked) the
 * defaults apply and changes last until the tab closes.
 */
export type Prefs = {
  /** Quiet UI sounds on this device. On by default. */
  sounds: boolean;
};

const KEY = "zack.prefs";
const defaults: Prefs = { sounds: true };
const listeners = new Set<() => void>();
let current: Prefs | null = null;

let storageBound = false;

/**
 * Parses stored preferences, honouring an explicit opt-out from the older
 * two-switch schema (`muteCopyTick: true` wins even if `completeSound` was on).
 */
export function parseStoredPrefs(raw: string | null): Prefs {
  if (!raw) return defaults;
  try {
    const stored = JSON.parse(raw) as Record<string, unknown> | null;
    if (!stored || typeof stored !== "object") return defaults;
    if (typeof stored.sounds === "boolean") {
      return { sounds: stored.sounds };
    }
    if (stored.muteCopyTick === true) {
      return { sounds: false };
    }
    return defaults;
  } catch {
    return defaults;
  }
}

function hasLegacyKeys(raw: string | null): boolean {
  if (!raw) return false;
  try {
    const stored = JSON.parse(raw) as Record<string, unknown> | null;
    if (!stored || typeof stored !== "object") return false;
    return (
      typeof stored.sounds !== "boolean" ||
      "completeSound" in stored ||
      "muteCopyTick" in stored
    );
  } catch {
    return false;
  }
}

function bindStorageListener() {
  if (storageBound || typeof window === "undefined") return;
  storageBound = true;
  window.addEventListener("storage", (event) => {
    if (event.key !== KEY && event.key !== null) return;
    current = parseStoredPrefs(event.newValue);
    for (const listener of listeners) listener();
  });
}

function read(): Prefs {
  bindStorageListener();
  if (current) return current;
  let raw: string | null = null;
  try {
    raw = localStorage.getItem(KEY);
  } catch {
    // Storage unavailable: the defaults apply.
  }
  current = parseStoredPrefs(raw);
  if (hasLegacyKeys(raw)) {
    try {
      localStorage.setItem(KEY, JSON.stringify(current));
    } catch {
      // A failed write must not change what the person hears.
    }
  }
  return current;
}

export function getPrefs() {
  return typeof window === "undefined" ? defaults : read();
}

export function setPref<K extends keyof Prefs>(key: K, value: Prefs[K]) {
  current = { ...read(), [key]: value };
  try {
    localStorage.setItem(KEY, JSON.stringify(current));
  } catch {
    // Storage unavailable: the choice holds for this tab only.
  }
  for (const listener of listeners) listener();
}

export function subscribePrefs(listener: () => void) {
  bindStorageListener();
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** Clears the in-memory cache so tests can re-read from storage. */
export function resetPrefsCache() {
  current = null;
}

export function usePrefs() {
  return useSyncExternalStore(subscribePrefs, read, () => defaults);
}
