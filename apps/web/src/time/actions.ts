import { useQuery, useQueryClient } from "@tanstack/react-query";
import type { OpInput, OpName } from "@zack/core";
import { useCallback, useRef, useState } from "react";
import { type Translate, useT } from "../i18n";
import { errorText, opKey, opQuery, opWithEvents } from "../lib/api";
import { toast, undoToast } from "../ui/Toast";
import { defaultZone } from "./model";

export const timerKey = opKey("time.status", {});
export function useTimeSettings(enabled = true) {
  const config = useQuery({ ...opQuery("time.settings", {}), enabled }).data;
  return { config, zone: config?.timezone ?? defaultZone };
}
const timeScopes = [
  "time.status",
  "time.phrase",
  "time.active",
  "time.list",
  "time.week",
  "time.report",
  "time.audit",
  "time.overview",
  "time.invoices",
  "time.invoice_draft",
  "time.settings",
  "time.preferences",
  "time.favourites",
  "time.holidays",
  "time.absence_list",
  "time.balance",
  "time.budgets",
  "time.suggest_day",
  "client.list",
  "task.get",
  "task.list",
  "history.list",
  "inbox.list",
  "project.get",
  "project.list",
  "actor.list",
] as const;
/** The writes the time pages batch: copied or suggested entries and approvals. */
type StepName = "time.add" | "time.approve";
export type Step = {
  [N in StepName]: { name: N; input: OpInput<N> };
}[StepName];

/** What one step of a batch did: its result, or why the server refused it. */
export type Outcome =
  | { ok: true; data: unknown }
  | { ok: false; reason: string };

async function revert(events: string[], refresh: () => void, t: Translate) {
  try {
    for (const id of [...events].reverse())
      await opWithEvents("history.revert", { id });
    toast(t("webTime.rueckgaengigGemacht"));
  } catch (error) {
    toast.error(errorText(error));
  } finally {
    refresh();
  }
}

export function useTimeWrite() {
  const t = useT();
  const client = useQueryClient();
  const running = useRef(false);
  const [busy, setBusy] = useState(false);
  const refresh = useCallback(() => {
    void client.invalidateQueries({
      predicate: (query) =>
        query.queryKey[0] === "op" &&
        timeScopes.some((name) => query.queryKey[1] === name),
    });
  }, [client]);
  const write = useCallback(
    async <N extends OpName>(
      name: N,
      input: OpInput<N>,
      label?: string,
      patch?: () => () => void,
    ) => {
      if (running.current) return;
      running.current = true;
      setBusy(true);
      let rollback: (() => void) | undefined;
      try {
        if (patch) {
          await client.cancelQueries({
            predicate: (query) =>
              query.queryKey[0] === "op" &&
              String(query.queryKey[1]).startsWith("time."),
          });
          rollback = patch();
        }
        const result = await opWithEvents(name, input);
        if (label && result.events.length)
          undoToast(label, () => void revert(result.events, refresh, t));
        return result.data;
      } catch (error) {
        rollback?.();
        throw error;
      } finally {
        running.current = false;
        setBusy(false);
        refresh();
      }
    },
    [client, refresh, t],
  );
  /**
   * Several writes as one step: one toast, one undo. Failed steps are
   * reported, not fatal; a label function sees each step's outcome.
   */
  const writeAll = useCallback(
    async (
      steps: Step[],
      label:
        | string
        | ((done: number, failed: number, outcomes: Outcome[]) => string),
    ) => {
      if (running.current)
        return { done: 0, failed: [] as string[], outcomes: [] as Outcome[] };
      running.current = true;
      setBusy(true);
      const events: string[] = [];
      const failed: string[] = [];
      const outcomes: Outcome[] = [];
      try {
        for (const step of steps) {
          try {
            const result = await opWithEvents(step.name, step.input as never);
            events.push(...result.events);
            outcomes.push({ ok: true, data: result.data });
          } catch (error) {
            const reason = errorText(error);
            failed.push(reason);
            outcomes.push({ ok: false, reason });
          }
        }
        const done = steps.length - failed.length;
        const text =
          typeof label === "function"
            ? label(done, failed.length, outcomes)
            : failed.length
              ? `${t("webTime.batchLocked", { label, count: failed.length })}`
              : label;
        if (events.length)
          undoToast(text, () => void revert(events, refresh, t));
        // Nothing new was written, but the label says what happened instead.
        else if (done && typeof label === "function") toast(text);
        else if (failed[0]) toast.error(failed[0]);
        return { done, failed, outcomes };
      } finally {
        running.current = false;
        setBusy(false);
        refresh();
      }
    },
    [refresh, t],
  );
  return { write, writeAll, busy };
}
