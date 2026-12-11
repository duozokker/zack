import {
  type RefObject,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";

/**
 * Small pieces for fields that save what a person types while they keep
 * typing: an inline editor, a debounced search, a create row. The rule they
 * share: a save finishing is news about the text that was sent, never about
 * whatever the field holds by then.
 */

export type DraftState = {
  /** The text in the editor; `null` while it is closed. */
  draft: string | null;
  /** A save is on its way. The editor stays open and writable. */
  saving: boolean;
  /** Why the last save failed; cleared by typing. */
  error: string | null;
};

export type InlineDraftOptions = {
  /** Writes the text. Rejects with the reason when it fails. */
  save: (text: string) => Promise<unknown>;
  /** The sentence shown beside the field for a failure. */
  describe?: (failure: unknown) => string;
};

/**
 * One inline draft with at most one save in flight.
 *
 * - `open(text)` starts editing; the text is the baseline, saving it as it
 *   is writes nothing.
 * - `submit()` (Enter, leaving the field) saves the current text. While a
 *   save runs, another `submit()` waits for it instead of sending a second
 *   request; text typed meanwhile is kept.
 * - When a save succeeds the editor closes only if the text that was saved
 *   is still the text in it; otherwise it stays open with the newer text.
 * - When it fails the editor stays open with the text and the reason.
 * - `cancel()` closes the editor; a save still on its way no longer
 *   touches it.
 *
 * Plain object so it can be tested without a browser; `useInlineDraft`
 * binds it to a component.
 */
export function createInlineDraft(options: () => InlineDraftOptions) {
  let state: DraftState = { draft: null, saving: false, error: null };
  let baseline = "";
  let epoch = 0;
  let queued = false;
  const listeners = new Set<() => void>();
  const set = (next: Partial<DraftState>) => {
    state = { ...state, ...next };
    for (const listener of listeners) listener();
  };

  const submit = (): void => {
    if (state.draft === null) return;
    if (state.saving) {
      queued = true;
      return;
    }
    const text = state.draft.trim();
    if (text === baseline.trim()) {
      set({ draft: null, error: null });
      return;
    }
    const mine = epoch;
    queued = false;
    set({ saving: true, error: null });
    const { save, describe } = options();
    save(text).then(
      () => {
        if (mine !== epoch) return;
        baseline = text;
        const current = state.draft?.trim() === text;
        set({ saving: false, ...(current ? { draft: null } : {}) });
        if (!current && queued) submit();
      },
      (failure) => {
        if (mine !== epoch) return;
        queued = false;
        set({
          saving: false,
          error: describe ? describe(failure) : String(failure),
        });
      },
    );
  };

  return {
    get: () => state,
    subscribe: (listener: () => void) => {
      listeners.add(listener);
      return () => void listeners.delete(listener);
    },
    open(text: string) {
      epoch++;
      queued = false;
      baseline = text;
      set({ draft: text, saving: false, error: null });
    },
    change(text: string) {
      if (state.draft !== null) set({ draft: text, error: null });
    },
    submit,
    cancel() {
      epoch++;
      queued = false;
      set({ draft: null, saving: false, error: null });
    },
  };
}

/** `createInlineDraft` for a component: the state plus the four actions. */
export function useInlineDraft(options: InlineDraftOptions) {
  const latest = useRef(options);
  latest.current = options;
  const [controller] = useState(() => createInlineDraft(() => latest.current));
  const state = useSyncExternalStore(
    controller.subscribe,
    controller.get,
    controller.get,
  );
  return {
    ...state,
    open: controller.open,
    change: controller.change,
    submit: controller.submit,
    cancel: controller.cancel,
  };
}

/**
 * Puts focus back on the control that opened an editor once the editor is
 * gone, so keyboard users land where they were. Only when the focus was lost
 * with the editor; a person who tabbed or clicked elsewhere keeps their place.
 */
export function useFocusBack(
  editing: boolean,
  trigger: RefObject<HTMLElement | null>,
) {
  const was = useRef(false);
  useLayoutEffect(() => {
    if (was.current && !editing) {
      const active = document.activeElement;
      if (!active || active === document.body) trigger.current?.focus();
    }
    was.current = editing;
  }, [editing, trigger]);
}

/**
 * Tells an async result whether the form that started it is still the one
 * on screen. The number moves whenever the form opens, closes or unmounts;
 * take a ticket when sending, and only act on the answer while it is valid.
 */
export function useInstanceTickets(key: unknown) {
  const generation = useRef(0);
  // biome-ignore lint/correctness/useExhaustiveDependencies: a new key is a new instance
  useEffect(() => {
    generation.current++;
    return () => void generation.current++;
  }, [key]);
  return () => {
    const mine = generation.current;
    return () => mine === generation.current;
  };
}

/**
 * A field that follows an outside value (the address bar) without losing
 * what is being typed. Values this field sent come back in order, some
 * perhaps never (a newer navigation replaced them); when one comes back it
 * is ours and ignored, and so is everything sent before it. Any other
 * change is from outside and replaces the text.
 */
export function useEchoGuard(value: string | undefined) {
  const sent = useRef<(string | undefined)[]>([]);
  const [text, setText] = useState(value ?? "");
  const seen = useRef(value);
  useEffect(() => {
    if (value === seen.current) return;
    seen.current = value;
    const at = sent.current.indexOf(value);
    if (at >= 0) {
      sent.current = sent.current.slice(at + 1);
      return;
    }
    sent.current = [];
    setText(value ?? "");
  }, [value]);
  return {
    text,
    setText,
    /** Call right before sending `next` out. */
    sending: (next: string | undefined) => {
      sent.current = [...sent.current, next];
    },
  };
}
