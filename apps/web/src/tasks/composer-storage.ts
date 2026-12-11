import { textLimit } from "@zack/core/text-limits";
import { type Language, translator } from "@zack/i18n";
import type { Priority, Side, Weight } from "./model";

/**
 * Past this length a pasted paragraph is split after its first sentence and
 * the composer offers to move the rest of a title into the details. A hint
 * for lists, not a limit: what the server takes is in `textLimit`.
 */
export const LONG_TITLE = 120;

/**
 * The composer refuses only what the server would refuse from this actor, so
 * a person's text is never too long.
 */
export function lengthProblem(
  title: string,
  body: string,
  kind: "human" | "agent",
  language: Language,
): { field: "title" | "body"; message: string } | null {
  const fields = [
    ["title", title, "errors.fieldTitle"],
    ["body", body, "errors.fieldBody"],
  ] as const;
  const t = translator(language);
  for (const [field, text, name] of fields) {
    const count = charCount(text);
    const limit = textLimit(field, kind);
    if (count > limit)
      return {
        field,
        message: t("errors.tooLongOver", {
          subject: t("errors.tooLongField", { field: t(name) }),
          count,
          limit,
          over: count - limit,
        }),
      };
  }
  return null;
}

export type ComposerRecurrence = {
  weekdays: number[];
  everyWeeks: number;
  time: string;
  label: string;
};

export type SavedComposerDraft = {
  title: string;
  body: string;
  assignee?: string | null;
  project: string | null;
  side: Side | null;
  weight: Weight;
  priority: Priority;
  dueOn: string | null;
  dueTime: string | null;
  recurrence: ComposerRecurrence | null;
  later: boolean;
  multiple?: boolean;
  withOptions: boolean;
  answers: string[];
  savedAt: number;
};

export type RememberedDefaults = {
  project?: string | null;
  side?: Side | null;
};

const DRAFT_MAX_AGE_MS = 7 * 86_400_000;
const draftKey = (handle: string) => `zack.composer.draft.${handle}`;
const defaultsKey = (handle: string) => `zack.composer.defaults.${handle}`;

/** Code-point length, matching server `checkText`. */
export const charCount = (value: string) => Array.from(value).length;

export function hasDraftContent(draft: {
  title: string;
  body: string;
  withOptions: boolean;
  answers: string[];
}) {
  return (
    draft.title.trim().length > 0 ||
    draft.body.trim().length > 0 ||
    (draft.withOptions && draft.answers.some((a) => a.trim().length > 0))
  );
}

export function loadComposerDraft(handle: string): SavedComposerDraft | null {
  try {
    const raw = localStorage.getItem(draftKey(handle));
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Partial<SavedComposerDraft>;
    if (
      !parsed ||
      typeof parsed !== "object" ||
      typeof parsed.title !== "string" ||
      typeof parsed.body !== "string"
    )
      return null;
    if (
      typeof parsed.savedAt === "number" &&
      Date.now() - parsed.savedAt > DRAFT_MAX_AGE_MS
    ) {
      localStorage.removeItem(draftKey(handle));
      return null;
    }
    const answers = Array.isArray(parsed.answers)
      ? parsed.answers.filter((a): a is string => typeof a === "string")
      : ["", ""];
    const draft: SavedComposerDraft = {
      title: parsed.title,
      body: parsed.body,
      assignee:
        parsed.assignee === null || typeof parsed.assignee === "string"
          ? parsed.assignee
          : undefined,
      project: typeof parsed.project === "string" ? parsed.project : null,
      side:
        parsed.side === "sales" || parsed.side === "produkt"
          ? parsed.side
          : null,
      weight:
        parsed.weight === "big" ||
        parsed.weight === "hard" ||
        parsed.weight === "easy"
          ? parsed.weight
          : "easy",
      priority:
        parsed.priority === "high" ||
        parsed.priority === "mid" ||
        parsed.priority === "low"
          ? parsed.priority
          : "mid",
      dueOn: typeof parsed.dueOn === "string" ? parsed.dueOn : null,
      dueTime: typeof parsed.dueTime === "string" ? parsed.dueTime : null,
      recurrence:
        parsed.recurrence &&
        typeof parsed.recurrence === "object" &&
        Array.isArray(parsed.recurrence.weekdays) &&
        typeof parsed.recurrence.everyWeeks === "number" &&
        typeof parsed.recurrence.time === "string" &&
        typeof parsed.recurrence.label === "string"
          ? parsed.recurrence
          : null,
      later: Boolean(parsed.later),
      ...(parsed.multiple === true ? { multiple: true } : {}),
      withOptions: Boolean(parsed.withOptions),
      answers: answers.length >= 2 ? answers.slice(0, 4) : ["", ""],
      savedAt: typeof parsed.savedAt === "number" ? parsed.savedAt : Date.now(),
    };
    return hasDraftContent(draft) ? draft : null;
  } catch {
    return null;
  }
}

export function saveComposerDraft(
  handle: string,
  draft: Omit<SavedComposerDraft, "savedAt">,
) {
  try {
    if (!hasDraftContent(draft)) {
      localStorage.removeItem(draftKey(handle));
      return;
    }
    localStorage.setItem(
      draftKey(handle),
      JSON.stringify({ ...draft, savedAt: Date.now() }),
    );
  } catch {
    // Ignore storage quota or privacy-mode errors.
  }
}

/** The text of a send in flight. The sheet can close and reopen while it runs. */
type Sent = { title: string; body: string };
let sending: Sent | null = null;
const sentListeners = new Set<(sent: Sent) => void>();

/** Starts a send; false while another one is still running (any sheet instance). */
export function beginSend(sent: Sent) {
  if (sending) return false;
  sending = sent;
  return true;
}

/**
 * Ends the running send. On success, the stored draft is dropped only if it
 * still holds what was sent, and every open sheet clears the fields that still
 * hold it, so text typed while the send ran is kept.
 */
export function endSend(handle: string, saved: boolean) {
  const sent = sending;
  sending = null;
  if (!sent || !saved) return;
  const draft = loadComposerDraft(handle);
  if (draft && draft.title === sent.title && draft.body === sent.body)
    clearComposerDraft(handle);
  for (const listener of sentListeners) listener(sent);
}

export function onSent(listener: (sent: Sent) => void) {
  sentListeners.add(listener);
  return () => {
    sentListeners.delete(listener);
  };
}

export function clearComposerDraft(handle: string) {
  try {
    localStorage.removeItem(draftKey(handle));
  } catch {
    // Ignore storage errors.
  }
}

export function loadComposerDefaults(handle: string): RememberedDefaults {
  try {
    const raw = localStorage.getItem(defaultsKey(handle));
    if (!raw) return {};
    const parsed = JSON.parse(raw) as Partial<RememberedDefaults>;
    if (!parsed || typeof parsed !== "object") return {};
    return {
      ...(parsed.project === null || typeof parsed.project === "string"
        ? { project: parsed.project }
        : {}),
      ...(parsed.side === null ||
      parsed.side === "sales" ||
      parsed.side === "produkt"
        ? { side: parsed.side }
        : {}),
    };
  } catch {
    return {};
  }
}

export function saveComposerDefaults(
  handle: string,
  defaults: RememberedDefaults,
) {
  try {
    localStorage.setItem(defaultsKey(handle), JSON.stringify(defaults));
  } catch {
    // Ignore storage errors.
  }
}

/**
 * Splits a pasted multi-line block (or a single long paragraph pasted into an
 * empty title) so line 1 becomes the title and the rest lands in Details.
 */
export function splitPastedText(
  raw: string,
  currentTitle: string,
  selectionStart: number,
  selectionEnd: number,
  currentBody: string,
): { title: string; body: string; split: boolean; caret: number } | null {
  const normalized = raw.replace(/\r\n?/g, "\n");
  if (normalized.includes("\n")) {
    const lines = normalized.split("\n");
    const firstIndex = lines.findIndex((line) => line.trim().length > 0);
    if (firstIndex < 0) return null;
    const head = lines[firstIndex].trim();
    const rest = lines
      .slice(firstIndex + 1)
      .join("\n")
      .replace(/^\n+/, "")
      .replace(/\s+$/, "");
    if (!rest) return null;
    const before = currentTitle.slice(0, selectionStart);
    const after = currentTitle.slice(selectionEnd);
    const title = `${before}${head}${after}`;
    const body = currentBody.trim()
      ? `${currentBody.trimEnd()}\n\n${rest}`
      : rest;
    return {
      title,
      body,
      split: true,
      caret: before.length + head.length,
    };
  }

  // Single long paragraph pasted into an empty (or fully-selected) title:
  // break after the first sentence when it fits the title limit.
  const replacingAll =
    selectionStart === 0 && selectionEnd === currentTitle.length;
  const trimmed = normalized.trim();
  if (
    (currentTitle.trim() === "" || replacingAll) &&
    charCount(trimmed) > LONG_TITLE
  ) {
    const sentenceEnd = /[.!?](?:\s+|$)/.exec(trimmed);
    if (sentenceEnd && sentenceEnd.index >= 12) {
      const cut = sentenceEnd.index + 1;
      const head = trimmed.slice(0, cut).trim();
      const rest = trimmed.slice(cut).trim();
      if (head && rest && charCount(head) <= LONG_TITLE) {
        const body = currentBody.trim()
          ? `${currentBody.trimEnd()}\n\n${rest}`
          : rest;
        return {
          title: head,
          body,
          split: true,
          caret: head.length,
        };
      }
    }
  }

  return null;
}
