import { z } from "zod";
import { conflict } from "../errors.ts";
import { defineOp } from "./define.ts";
import {
  clearTaskInbox,
  date,
  daysAfter,
  getTask,
  notify,
  stamp,
  taskRef,
} from "./fields.ts";

/**
 * Plans a task on a day (status todo, keeping doing) or clears the day
 * (backlog). The task sheet and the to-do list share this operation.
 */
const plan = defineOp({
  name: "todo.plan",
  summary: "Plan a task on a day; on null clears the day.",
  kind: "write",
  positional: ["id", "on"],
  input: z.strictObject({
    id: taskRef,
    on: date.nullable().describe("Day, or null for no day."),
  }),
  async handler(ctx, { id, on }) {
    const task = await getTask(ctx, id);
    if (["done", "trash", "draft", "review"].includes(task.status))
      conflict(
        task.status === "review"
          ? `Z-${task.num} is waiting for approval; approve or send it back first.`
          : `Z-${task.num} is ${task.status}; reopen it first.`,
      );
    const holder =
      ctx.actor.kind === "agent" && ctx.actor.ownerId
        ? ctx.actor.ownerId
        : ctx.actor.id;
    const changed = await ctx.audit.update("task", task, {
      status: on ? (task.status === "doing" ? "doing" : "todo") : "backlog",
      plannedOn: on,
      expiresAt: on
        ? null
        : task.dueOn
          ? null
          : daysAfter(ctx.now, 7).toISOString(),
      // Planning a day takes unassigned work; clearing the day takes nothing.
      assigneeId: task.assigneeId ?? (on ? holder : null),
      updatedAt: stamp(ctx),
    });
    await clearTaskInbox(ctx, task, "expiry", "rescheduled");
    if (
      !task.assigneeId &&
      changed.assigneeId &&
      changed.options?.length &&
      !changed.answer
    )
      await notify(ctx, changed, "answer", changed.assigneeId);
    return changed;
  },
});

export const planOps = [plan] as const;
