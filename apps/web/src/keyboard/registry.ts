import {
  useEffect,
  useLayoutEffect,
  useRef,
  useSyncExternalStore,
} from "react";
import { tinykeys } from "tinykeys";
import { type ShortcutDef, type ShortcutId, shortcuts } from "./shortcuts";

/**
 * Scopes decide which handlers may fire. The top of the stack is active:
 * `app` is the page, `panel` the open task panel; dialogs (palette, composer,
 * pickers, help) push `modal`, where only `"*"` handlers fire.
 */
export type Scope = "app" | "panel" | "modal";
/** Returned by a shortcut handler that does not take this key press. */
export const pass = Symbol("pass");

type Handler = {
  scope: Scope[] | "*";
  /** Only these of the shortcut's keys; the others pass on. */
  keys?: readonly string[];
  run: (event: KeyboardEvent) => unknown;
};

const handlers = new Map<ShortcutId, Handler[]>();
let scopes: { id: number; scope: Scope }[] = [];
let scopeSequence = 0;
const scopeListeners = new Set<() => void>();

const activeScope = (): Scope => scopes.at(-1)?.scope ?? "app";

function typingIn(target: EventTarget | null) {
  return (
    target instanceof HTMLElement &&
    (target.isContentEditable ||
      // An Inbox checkbox owns Space and leaves the other keys to its card.
      target.matches(
        "input:not([data-inbox-choice]), textarea, select, [role='combobox']",
      ))
  );
}

/**
 * Typing guard: when a field that had focus goes away (submitted and
 * unmounted, or blurred by a route change), plain letter keys stay quiet for
 * a moment, so the rest of a typing burst never turns into commands. Every
 * key swallowed this way extends the quiet time.
 */
const QUIET_MS = 400;
let quietUntil = 0;
let lastField: Element | null = null;
let lastFieldKeyAt = 0;
let lastEscapeAt = -Infinity;

function quietLetter(event: KeyboardEvent) {
  if (event.key.length !== 1 || event.ctrlKey || event.metaKey || event.altKey)
    return false;
  const now = performance.now();
  // A field typed into a moment ago is gone or no longer focused.
  const lost =
    lastField !== null &&
    lastField !== document.activeElement &&
    now - lastFieldKeyAt < QUIET_MS;
  if (!lost && now >= quietUntil) return false;
  quietUntil = now + QUIET_MS;
  return true;
}

function watchTyping() {
  const onKey = (event: KeyboardEvent) => {
    // Esc closes on purpose: the next key is meant as a command.
    if (event.key === "Escape") {
      lastField = null;
      lastEscapeAt = performance.now();
      return;
    }
    if (!typingIn(event.target)) return;
    lastField = event.target as Element;
    lastFieldKeyAt = performance.now();
  };
  const onFocusOut = (event: FocusEvent) => {
    // Focus left a field for nothing (route change, field hidden).
    const now = performance.now();
    if (
      typingIn(event.target) &&
      event.relatedTarget === null &&
      now - lastEscapeAt > QUIET_MS
    )
      quietUntil = now + QUIET_MS;
  };
  window.addEventListener("keydown", onKey, true);
  window.addEventListener("focusout", onFocusOut, true);
  return () => {
    window.removeEventListener("keydown", onKey, true);
    window.removeEventListener("focusout", onFocusOut, true);
  };
}

/**
 * Enter on a focused control inside the Inbox or a task row belongs to that
 * control (it presses the focused button): it cancels the run, ticks the ring,
 * opens the row's menu, sends the answer. Only the row's own
 * button (`data-row-open`) leaves Enter to the list, which opens the selected
 * row.
 */
function rowControl(event: KeyboardEvent) {
  return (
    event.key === "Enter" &&
    event.target instanceof Element &&
    event.target.matches(
      [
        "[data-task] :is(button, a[href]):not([data-row-open])",
        // A view tab, a menu trigger, or anything marked `data-own-enter`
        // (or inside something marked so) acts on its own Enter.
        ":is([role=tab], [aria-haspopup], [data-own-enter])",
        "[data-own-enter] :is(button, a[href], summary, [role=tab])",
        // A control inside the Inbox stack or list acts on its own Enter.
        "[data-inbox] :is(button, a[href], summary)",
      ].join(", "),
    )
  );
}

/** Runs the active handler of a shortcut; false when none took the event. */
function dispatch(id: ShortcutId, event: KeyboardEvent, keys: string) {
  const def: ShortcutDef = shortcuts[id];
  // A field that handled the key itself (⌘K for a link in the wiki editor) keeps it.
  if (event.defaultPrevented) return false;
  if (event.repeat && !def.repeat) return false;
  if (rowControl(event)) return false;
  if (!def.inInputs && typingIn(event.target)) return false;
  if (!def.inInputs && quietLetter(event)) return false;
  const scope = activeScope();
  const handler = handlers
    .get(id)
    ?.findLast(
      (entry) =>
        (entry.scope === "*" || entry.scope.includes(scope)) &&
        (!entry.keys || entry.keys.includes(keys)),
    );
  if (!handler) return false;
  // A handler that returns `pass` leaves the key to others (and the browser).
  if (handler.run(event) === pass) return false;
  event.preventDefault();
  return true;
}

/** Installs the single global key listener. Mount once, at the root. */
export function useKeyboardRoot() {
  useEffect(() => {
    const entries = Object.entries(shortcuts).flatMap(([id, def]) =>
      def.keys.map((keys) => [keys, id as ShortcutId] as const),
    );
    // Sequences first, so "g b" wins over "b" (tinykeys fires the first match).
    entries.sort((a, b) => b[0].split(" ").length - a[0].split(" ").length);
    // Several shortcuts may share a key (↑ moves in a list, passes on in the
    // inbox); the first one with an active handler takes the event.
    const byKeys = new Map<string, ShortcutId[]>();
    for (const [keys, id] of entries)
      byKeys.set(keys, [...(byKeys.get(keys) ?? []), id]);
    const map = Object.fromEntries(
      [...byKeys].map(([keys, ids]) => [
        keys,
        (event: KeyboardEvent) => ids.some((id) => dispatch(id, event, keys)),
      ]),
    );
    const unwatch = watchTyping();
    const unbind = tinykeys(window, map, {
      ignore: (event) => event.isComposing,
    });
    return () => {
      unwatch();
      unbind();
    };
  }, []);
}

/**
 * Binds a handler to a shortcut from the registry while the component is
 * mounted. The latest handler is always used; no need to memoize it.
 */
export function useShortcut(
  id: ShortcutId,
  run: (event: KeyboardEvent) => unknown,
  {
    scope = "app",
    enabled = true,
    keys,
  }: {
    scope?: Scope | Scope[] | "*";
    enabled?: boolean;
    /** Take only these of the shortcut's keys (e.g. J but not ↓). */
    keys?: readonly string[];
  } = {},
) {
  const scopeKey = scope === "*" ? "*" : [scope].flat().sort().join(" ");
  const keyList = keys?.join("\n");
  const latest = useRef(run);
  useLayoutEffect(() => {
    latest.current = run;
  });
  useEffect(() => {
    if (!enabled) return;
    const handler: Handler = {
      scope: scopeKey === "*" ? "*" : (scopeKey.split(" ") as Scope[]),
      keys: keyList?.split("\n"),
      run: (event) => latest.current(event),
    };
    handlers.set(id, [...(handlers.get(id) ?? []), handler]);
    return () => {
      handlers.set(
        id,
        (handlers.get(id) ?? []).filter((entry) => entry !== handler),
      );
    };
  }, [id, scopeKey, keyList, enabled]);
}

/** Pushes a scope while `active` is true (e.g. while a dialog is open). */
export function useScope(scope: Scope, active: boolean) {
  useEffect(() => {
    if (!active) return;
    const entry = { id: ++scopeSequence, scope };
    scopes = [...scopes, entry];
    for (const listener of scopeListeners) listener();
    return () => {
      scopes = scopes.filter((item) => item.id !== entry.id);
      for (const listener of scopeListeners) listener();
    };
  }, [scope, active]);
}

/** The currently active scope, for components that render differently in a modal. */
export function useActiveScope() {
  return useSyncExternalStore(
    (listener) => {
      scopeListeners.add(listener);
      return () => scopeListeners.delete(listener);
    },
    activeScope,
    () => "app" as const,
  );
}

/** True on Apple platforms, false during SSR. */
export function useMac() {
  return useSyncExternalStore(
    () => () => {},
    () => /Mac|iPhone|iPad/.test(navigator.platform),
    () => false,
  );
}
