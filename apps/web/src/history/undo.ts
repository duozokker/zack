import type { OpInput } from "@zack/core";
import { t } from "@zack/i18n";
import { documentLanguage } from "../i18n";
import { errorText, op } from "../lib/api";
import { toast, undoToast } from "../ui/Toast";

/**
 * Reverts the newest event matching `filter` and `opName` through
 * `history.revert`. Used to undo writes that have no inverse operation
 * (removing a timeline entry, archiving a project).
 */
export async function revertLatest(
  filter: OpInput<"history.list">,
  opName: string,
) {
  const events = await op("history.list", { ...filter, limit: 20 });
  const event = events.find((e) => e.op === opName);
  // i18n-ignore: mapped through lib/errors.ts
  if (!event) throw new Error("Nothing left to undo.");
  return op("history.revert", { id: event.id });
}

/** Reverts the events one call produced (`opWithEvents`), newest first. */
export async function revertEvents(ids: string[]) {
  for (const id of [...ids].reverse()) await op("history.revert", { id });
}

/**
 * Shows an undo toast for a page-level write. `Z` reaches it through the
 * shell's one undo key (`undoVisibleToast`), so the newest visible toast
 * wins and each undo runs at most once. Task actions keep their own stack
 * (`useTaskActions`) for when no toast is showing.
 */
export function offerUndo(message: string, undo: () => Promise<unknown>) {
  undoToast(message, () => {
    const language = documentLanguage();
    undo().then(
      () => toast(t(language, "webHistory.revertedToast")),
      (error) => toast.error(errorText(error, language)),
    );
  });
}

/** Kept for callers that think in hooks; the offer is global. */
export function useUndo() {
  return offerUndo;
}
