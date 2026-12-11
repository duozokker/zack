import { useMutation, useQueryClient } from "@tanstack/react-query";
import type { OpInput, OpName } from "@zack/core";
import { useMemo } from "react";
import { useLanguage, useT } from "../i18n";
import { ApiError, errorText, opKey, opWithEvents } from "../lib/api";
import { completeTick, playSound } from "../settings/sound";
import { useMe } from "../shell/data";
import { toast, undoToast } from "../ui/Toast";
import { applyBatch, BatchRefusal, type TaskJob } from "./batch";
import { dueLabel, type Status, type TaskCard, taskId } from "./model";
import { patchTaskCache, type TaskPatch } from "./queries";

type TaskRef = Pick<TaskCard, "num" | "title"> &
  Partial<Pick<TaskCard, "status" | "weight">>;

type UndoEntry = {
  num?: number;
  /** The ops of one action, in the order they ran; undone newest first. */
  events: string[];
  toastId?: string | number;
  /** Who made it: a caller that must undo exactly its own write (`tagged`). */
  tag?: object;
};
let undoQueue = Promise.resolve();
let activeTag: object | undefined;
/** Most recent undoable action last. Shared by every list, the panel and `Z`. */
const undoStack: UndoEntry[] = [];

/** One more op that belongs to the same action. */
export type ChainStep = {
  [N in OpName]: { name: N; input: OpInput<N> };
}[OpName];

type Run = <N extends OpName>(args: {
  task?: TaskRef;
  name: N;
  input: OpInput<N>;
  patch?: TaskPatch;
  /** Toast text; when set, the action can be undone with Z. */
  undoLabel?: string;
  /** The caller shows the error next to its field; no error toast. */
  inline?: boolean;
  /** Ops that run after the first and are undone together with it. */
  chain?: ChainStep[];
}) => Promise<unknown>;

/**
 * Every write on a task, with optimistic cache updates, error rollback,
 * an undo toast and `undo()` (also bound to `Z`) through `history.revert`.
 */
export function useTaskActions() {
  const t = useT();
  const language = useLanguage();
  const client = useQueryClient();
  const me = useMe();
  const mutationFn = ({ name, input }: { name: OpName; input: unknown }) =>
    opWithEvents(name, input as never);
  const mutation = useMutation({ mutationFn });
  const { mutateAsync } = mutation;
  // An inline edit fails at once when offline instead of waiting for the
  // connection: the editor then offers to discard it, and nothing discarded
  // may be sent later.
  const { mutateAsync: sendNow } = useMutation({
    mutationFn,
    networkMode: "always",
  });

  return useMemo(() => {
    const refresh = (num?: number) => {
      if (num === undefined) {
        void client.invalidateQueries({ queryKey: ["op"] });
        return;
      }
      void client.invalidateQueries({ queryKey: opKey("task.list") });
      void client.invalidateQueries({
        predicate: (query) =>
          query.queryKey[0] === "op" &&
          String(query.queryKey[1]).startsWith("time."),
      });
      void client.invalidateQueries({ queryKey: opKey("project.list") });
      void client.invalidateQueries({
        queryKey: opKey("task.get", { id: num }),
      });
      void client.invalidateQueries({ queryKey: opKey("inbox.list") });
      void client.invalidateQueries({ queryKey: opKey("history.list") });
      void client.invalidateQueries({ queryKey: opKey("comment.list") });
    };

    const undoEntry = (entry: UndoEntry) => {
      const revert = async () => {
        if (!undoStack.includes(entry)) return false;
        const errors = [];
        for (let i = entry.events.length - 1; i >= 0; i--) {
          try {
            await sendNow({
              name: "history.revert",
              input: { id: entry.events[i] },
            });
            entry.events.splice(i, 1);
          } catch (error) {
            // i18n-ignore: legacy server conflict identifies an event reverted in history.
            if (
              error instanceof ApiError &&
              error.code === "conflict" &&
              error.message === "This event has already been reverted."
            )
              entry.events.splice(i, 1);
            else {
              if (
                error instanceof ApiError &&
                ["forbidden", "not_found"].includes(error.code)
              )
                entry.events.splice(i, 1);
              errors.push(errorText(error, language));
            }
          }
        }
        if (entry.toastId !== undefined) toast.dismiss(entry.toastId);
        refresh(entry.num);
        if (entry.events.length) {
          playSound("error");
          entry.toastId = undoToast(
            [...new Set(errors)].join(", "),
            () => void undoEntry(entry),
            undoStack.at(-1) === entry,
          );
          return false;
        }
        undoStack.splice(undoStack.indexOf(entry), 1);
        if (errors.length) {
          toast.error(errors.join(", "));
          return false;
        }
        toast(t("webTasks.undone"));
        return true;
      };
      const result = undoQueue.then(revert);
      undoQueue = result.then(
        () => {},
        () => {},
      );
      return result;
    };

    const run: Run = async ({
      task,
      name,
      input,
      patch,
      undoLabel,
      inline,
      chain = [],
    }) => {
      // Read before the first await: the caller's tag, if it set one.
      const tag = activeTag;
      await client.cancelQueries({ queryKey: opKey("task.list") });
      const restore =
        patch && task
          ? patchTaskCache(client, task.num, patch, me.handle)
          : () => {};
      const events: string[] = [];
      let failed = false;
      try {
        const send = inline ? sendNow : mutateAsync;
        const result = await send({ name, input });
        events.push(...result.events);
        for (const step of chain) {
          const result = await send(step);
          events.push(...result.events);
        }
        return result.data;
      } catch (error) {
        failed = true;
        restore();
        if (!inline) {
          playSound("error");
          toast.error(errorText(error, language));
        }
        throw error;
      } finally {
        if (undoLabel && events.length) {
          const entry: UndoEntry = { num: task?.num, events, tag };
          undoStack.push(entry);
          // A later step failed: the earlier writes stand and can be undone.
          const baseLabel = failed
            ? t("webTasks.partialUndo", { label: undoLabel })
            : undoLabel;
          entry.toastId = undoToast(
            `${baseLabel}${task ? ` · ${taskId(task.num)}` : ""}`,
            () => void undoEntry(entry),
          );
        }
        refresh(task?.num);
      }
    };
    const quiet = (promise: Promise<unknown>) => promise.catch(() => undefined);

    const setStatus = (task: TaskRef, status: Status, label: string) => {
      const timer = client.getQueryData<
        import("@zack/core").OpOutput<"time.status">
      >(opKey("time.status", {}))?.entry;
      // A person's status change is final; only agents' big work waits for review.
      return quiet(
        run({
          task,
          name: "task.status",
          input: { id: task.num, status },
          patch: { status },
          undoLabel:
            status === "done" && timer?.task?.num === task.num
              ? t("webTasks.timerStopped", { label })
              : label,
        }).then((data) => {
          if (status === "done" && task.status !== "done") completeTick();
          return data;
        }),
      );
    };

    return {
      run,
      batch: async (jobs: TaskJob[]) => {
        const { events, failures, changed } = await applyBatch(jobs, sendNow);
        const label = failures.length
          ? t("taskSelection.failed", {
              changed: changed.length,
              failed: failures.length,
              reason: failures
                .map(
                  ({ num, error }) =>
                    `${taskId(num)} · ${error instanceof BatchRefusal ? error.message : errorText(error, language)}`,
                )
                .join(", "),
            })
          : changed.length
            ? t("taskSelection.applied", { count: changed.length })
            : t("taskSelection.noChange");
        if (events.length) {
          const entry: UndoEntry = { events };
          undoStack.push(entry);
          entry.toastId = undoToast(label, () => void undoEntry(entry));
        } else toast(label);
        refresh();
        return changed;
      },
      /** Runs `start` so that every write it starts carries `tag`. */
      tagged: <T>(tag: object, start: () => T): T => {
        activeTag = tag;
        try {
          return start();
        } finally {
          activeTag = undefined;
        }
      },
      /** Undoes exactly the writes made under `tag`; false when nothing was undone. */
      undoTag: async (tag: object) => {
        const entries = undoStack.filter((entry) => entry.tag === tag);
        let all = entries.length > 0;
        for (const entry of entries.toReversed())
          all = (await undoEntry(entry)) && all;
        return all;
      },
      setStatus,
      complete: (task: TaskRef) => {
        if (task.status === "review") {
          return quiet(
            run({
              task,
              name: "task.approve",
              input: { id: task.num },
              patch: { status: "done" },
              undoLabel:
                client.getQueryData<
                  import("@zack/core").OpOutput<"time.status">
                >(opKey("time.status", {}))?.entry?.task?.num === task.num
                  ? t("webTasks.approvedTimerStopped")
                  : t("webTasks.approved"),
            }).then((data) => {
              completeTick();
              return data;
            }),
          );
        }
        return setStatus(task, "done", t("labels.statusDone"));
      },
      plan: (task: TaskRef, on: string | null) =>
        quiet(
          run({
            task,
            name: "todo.plan",
            input: { id: task.num, on },
            patch: {
              plannedOn: on,
              status: on
                ? task.status === "doing"
                  ? "doing"
                  : "todo"
                : "backlog",
              ...(on ? { expiresAt: null } : {}),
            },
            undoLabel: on
              ? t("webTasks.plannedFor", {
                  date: dueLabel(on, undefined, language),
                })
              : t("webTasks.planCleared"),
          }),
        ),
      extend: (
        task: TaskRef & { dueOn?: string | null; expiresAt?: string | null },
      ) => {
        if (task.dueOn) return Promise.resolve();
        const nextExpiry = new Date(
          Math.max(Date.now(), Date.parse(task.expiresAt ?? "") || 0) +
            7 * 86_400_000,
        ).toISOString();
        return quiet(
          run({
            task,
            name: "task.extend",
            input: { id: task.num },
            patch: { expiresAt: nextExpiry },
            undoLabel: t("webTasks.keepSevenDays"),
          }),
        );
      },
      // One click, no reason needed; a reason given becomes a comment.
      restore: (
        task: TaskRef,
        reason = "",
        status: "todo" | "backlog" = "backlog",
      ) =>
        run({
          task,
          name: "task.restore",
          input: { id: task.num, ...(reason ? { reason } : {}), status },
          patch: { status },
          undoLabel: t("webTasks.restored"),
        }),
      claim: (task: TaskRef) =>
        quiet(
          run({
            task,
            name: "task.claim",
            input: { id: task.num },
            patch: { assignee: me.handle, status: "doing" },
            undoLabel: t("webTasks.claimed"),
          }),
        ),
      release: (task: TaskRef) =>
        quiet(
          run({
            task,
            name: "task.release",
            input: { id: task.num },
            patch: { assignee: null, status: "todo" },
            undoLabel: t("webTasks.backToPinboard"),
          }),
        ),
      /** Starts a task, or puts a started one back to open. */
      toggleStart: (task: TaskRef) =>
        task.status === "doing"
          ? setStatus(task, "todo", t("webTasks.paused"))
          : setStatus(task, "doing", t("webTasks.started")),
      toBacklog: (task: TaskRef) =>
        setStatus(task, "backlog", t("webTasks.toBacklog")),
      toTrash: (task: TaskRef) =>
        setStatus(task, "trash", t("webTasks.toTrash")),
      approve: (task: TaskRef) =>
        quiet(
          run({
            task,
            name: "task.approve",
            input: { id: task.num },
            patch: { status: task.status === "draft" ? "todo" : "done" },
            undoLabel:
              task.status !== "draft" &&
              client.getQueryData<import("@zack/core").OpOutput<"time.status">>(
                opKey("time.status", {}),
              )?.entry?.task?.num === task.num
                ? t("webTasks.approvedTimerStopped")
                : t("webTasks.approved"),
          }).then((data) => {
            if (task.status === "review") completeTick();
            return data;
          }),
        ),
      reject: (task: TaskRef, reason?: string) =>
        quiet(
          run({
            task,
            name: "task.reject",
            input: { id: task.num, reason },
            patch: { status: task.status === "draft" ? "trash" : "todo" },
            undoLabel:
              task.status === "draft"
                ? t("webTasks.discarded")
                : t("webTasks.handedBack"),
          }),
        ),
      assign: (task: TaskRef, assignee: string | null) =>
        quiet(
          run({
            task,
            name: "task.assign",
            input: { id: task.num, assignee },
            patch: { assignee },
            undoLabel: assignee
              ? t("webTasks.assignedTo", { handle: assignee })
              : t("webTasks.unassignedToast"),
          }),
        ),
      /** Edits fields. Rejects with the server error so editors can show it inline. */
      update: (
        task: TaskRef,
        fields: Omit<OpInput<"task.update">, "id">,
        { undoLabel, inline }: { undoLabel?: string; inline?: boolean } = {},
      ) =>
        run({
          task,
          name: "task.update",
          input: { id: task.num, ...fields },
          patch: {
            ...fields,
            ...(fields.options !== undefined ? { answer: null } : {}),
          },
          undoLabel,
          inline,
        }),
      block: (task: TaskRef, text: string) =>
        run({
          task,
          name: "task.block",
          input: { id: task.num, text },
          patch: { blocker: text },
          undoLabel: t("webTasks.blockerSet"),
          inline: true,
        }),
      unblock: (task: TaskRef) =>
        quiet(
          run({
            task,
            name: "task.unblock",
            input: { id: task.num },
            patch: { blocker: null },
            undoLabel: t("webTasks.blockerCleared"),
          }),
        ),
      answer: (task: TaskRef, answer: string | string[]) =>
        quiet(
          run({
            task,
            name: "task.answer",
            input: Array.isArray(answer)
              ? { id: task.num, selections: answer }
              : { id: task.num, answer },
            patch: {
              answer: Array.isArray(answer) ? answer.join(" · ") : answer,
            },
            undoLabel: t("webTasks.answered"),
          }),
        ),
      /** Reverts the most recent undoable action. */
      undo: () => {
        const entry = undoStack.at(-1);
        if (entry) void undoEntry(entry);
        else toast(t("webTasks.nothingToUndo"));
      },
    };
  }, [client, language, me.handle, mutateAsync, sendNow, t]);
}

export type TaskActions = ReturnType<typeof useTaskActions>;
