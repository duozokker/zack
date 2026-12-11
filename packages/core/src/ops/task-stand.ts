import { t } from "@zack/i18n";
import { and, eq, isNull } from "drizzle-orm";
import { z } from "zod";
import { actor } from "../db/schema.ts";
import { forbidden, validation } from "../errors.ts";
import { fieldLimits } from "../text-limits.ts";
import { defineOp, type OpContext, type RunContext } from "./define.ts";
import { getTask, stamp, type Task, taskRef } from "./fields.ts";
import { requestLine, requestText } from "./request-text.ts";
import { recordTaskRunText } from "./requests.ts";

const stand = z.strictObject({
  id: taskRef,
  goal: requestLine(
    fieldLimits.standLine,
    "What should be true when this task is done?",
  ),
  done: requestLine(fieldLimits.standLine, "What changed or was verified?"),
  next: requestLine(fieldLimits.standLine, "The next concrete step."),
  where: requestLine(
    fieldLimits.standLine,
    "Where to pick up: branch, commit, path or task history.",
  ),
  open: requestLine(
    fieldLimits.standLine,
    "Open issues, if-then contingencies and what to leave untouched.",
  ),
});
const standNotes = stand.omit({ id: true });

/** Resolve delegation inside the write transaction. Classic tokens can outlive the owner. */
export async function ownerAssignee(ctx: OpContext, task: Task) {
  const agent = ctx.actor;
  if (
    agent.kind !== "agent" ||
    !agent.ownerId ||
    task.assigneeId !== agent.ownerId ||
    task.status === "trash"
  )
    return undefined;
  const owner = await ctx.db.query.actor.findFirst({
    columns: { id: true },
    where: and(
      eq(actor.id, agent.ownerId),
      eq(actor.kind, "human"),
      isNull(actor.disabledAt),
      isNull(actor.removedAt),
    ),
  });
  if (!owner) forbidden("Only an active human owner can delegate task writes.");
  return owner.id;
}

export const taskStand = defineOp({
  name: "task.stand",
  kind: "write",
  summary: "Write Stand on your task or your active owner’s.",
  positional: ["id"],
  input: stand,
  async handler(ctx, { id, ...notes }) {
    const task = await getTask(ctx, id);
    const forOwnerId = await ownerAssignee(ctx, task);
    if (
      ctx.actor.kind === "agent" &&
      task.assigneeId !== ctx.actor.id &&
      !forOwnerId
    )
      forbidden(
        "Agents may update Stand for tasks assigned to them or their owner.",
      );
    const { runId, status, language, recordedPrivately } =
      await recordTaskRunText(
        ctx,
        task.id,
        Object.entries(notes)
          .map(([field, text]) => `${field}: ${text}`)
          .join("\n"),
        { stand: notes },
      );
    if (status && runId && language) {
      notes = {
        goal: t(language, "serverErrors.runStandGoal", { num: task.num }),
        done: status,
        where: t(language, "serverErrors.runStandWhere", { id: runId }),
        next: t(language, "serverErrors.runHandoffStandNext"),
        open: t(language, "serverErrors.runHandoffStandOpen"),
      };
    }
    const written = await writeTaskStand(ctx, task, notes, runId, forOwnerId);
    return { ...written, ...(recordedPrivately && { recordedPrivately }) };
  },
});

export async function writeTaskStand(
  ctx: RunContext,
  task: Task,
  notes: z.output<typeof standNotes>,
  runId: string | null,
  forOwnerId?: string,
) {
  const parsed = standNotes.parse(notes);
  for (const note of Object.values(parsed)) requestText(note);
  const sender = task.assignedBy ?? task.creatorId;
  const first =
    task.assigneeId === ctx.actor.id &&
    sender !== ctx.actor.id &&
    !task.assignmentTakenAt;
  const takenFrom = first || task.assignmentTakenAt ? sender : undefined;
  const takenOverAt = first
    ? stamp(ctx)
    : (task.assignmentTakenAt ?? undefined);
  const value = {
    ...(takenOverAt ? { takenOverAt, takenFrom } : {}),
    ...parsed,
    by: ctx.actor.id,
    ...(forOwnerId ? { forOwnerId } : {}),
    at: stamp(ctx),
    current: true,
    runId,
  };
  await ctx.audit.update("task", task, {
    stand: value,
    ...(first ? { assignmentTakenAt: takenOverAt } : {}),
    updatedAt: stamp(ctx),
  });
  return value;
}

export function requireStand(
  ctx: OpContext,
  task: Task,
  { runId, forOwnerId }: { runId?: string; forOwnerId?: string } = {},
) {
  if (ctx.actor.kind !== "agent") return;
  if (
    !task.stand?.current ||
    task.stand.by !== ctx.actor.id ||
    task.stand.forOwnerId !== forOwnerId ||
    (runId && task.stand.runId !== runId)
  )
    validation(
      "Update task.stand before handing off, blocking or leaving the task open: goal, done, next, where, and open.",
    );
}

export function inheritedStand(task: Task) {
  return task.stand?.current
    ? { ...task.stand, current: false, runId: null }
    : task.stand;
}
