import { and, eq, isNull, lte, or, sql } from "drizzle-orm";
import { isAreaOn } from "../areas.ts";
import { type Db, writeTransaction } from "../db/index.ts";
import * as s from "../db/schema.ts";
import {
  assignmentEvent,
  dispatchableTask,
  hasRunInstructions,
  instructionsForDispatch,
} from "./dispatch-policy.ts";

export type Delivery = NonNullable<
  (typeof s.actor.$inferSelect)["workerDelivery"]
>;
export type WorkNotice = { id: string; task: number; delivery: Delivery };
const maxAttempts = 5;

/** Re-read eligibility before reserving an outbound notification. */
export async function sendWorkNotices(
  db: Db,
  now: Date,
  send: (notice: WorkNotice) => Promise<void>,
) {
  if (!(await isAreaOn(db, "runner"))) return;
  const scope = assignmentEvent(s.task.id);
  const candidates = await db
    .select({
      task: s.task,
      delivery: s.actor.workerDelivery,
      receipt: s.workerDelivery,
    })
    .from(s.task)
    .innerJoin(s.actor, eq(s.actor.id, s.task.assigneeId))
    .leftJoin(s.project, eq(s.project.id, s.task.projectId))
    .leftJoin(s.workerDelivery, sql`${s.workerDelivery.scope} = ${scope}`)
    .where(
      and(
        eq(s.actor.kind, "agent"),
        isNull(s.actor.disabledAt),
        sql`${s.actor.workerDelivery} is not null`,
        dispatchableTask(s.actor.id, now),
        hasRunInstructions({ db, now }),
        or(
          isNull(s.workerDelivery.id),
          and(
            isNull(s.workerDelivery.deliveredAt),
            lte(s.workerDelivery.nextAt, now.toISOString()),
            sql`${s.workerDelivery.attempt} < ${maxAttempts}`,
          ),
        ),
      ),
    )
    .orderBy(s.task.num)
    .limit(30);
  for (const candidate of candidates) {
    const reserved = await writeTransaction(db, async (tx) => {
      if (!(await isAreaOn(tx, "runner"))) return;
      const [row] = await tx
        .select({ task: s.task, delivery: s.actor.workerDelivery })
        .from(s.task)
        .innerJoin(s.actor, eq(s.actor.id, s.task.assigneeId))
        .leftJoin(s.project, eq(s.project.id, s.task.projectId))
        .where(
          and(
            eq(s.task.id, candidate.task.id),
            dispatchableTask(s.actor.id, now),
            isNull(s.actor.disabledAt),
          ),
        );
      if (
        !row?.delivery ||
        (row.delivery.mode === "slack" && !(await isAreaOn(tx, "slack")))
      )
        return;
      const dispatch = await instructionsForDispatch({ db: tx, now }, row.task);
      if (dispatch.rejected) return;
      const [receipt] = await tx
        .select()
        .from(s.workerDelivery)
        .where(eq(s.workerDelivery.scope, dispatch.scope));
      if (
        receipt &&
        (receipt.deliveredAt ||
          receipt.attempt >= maxAttempts ||
          Date.parse(receipt.nextAt) > now.getTime())
      )
        return;
      const attempt = (receipt?.attempt ?? 0) + 1;
      const values = {
        attempt,
        nextAt: new Date(
          now.getTime() + 30_000 * 2 ** (attempt - 1),
        ).toISOString(),
      };
      const [pending] = receipt
        ? await tx
            .update(s.workerDelivery)
            .set(values)
            .where(eq(s.workerDelivery.id, receipt.id))
            .returning()
        : await tx
            .insert(s.workerDelivery)
            .values({ ...values, taskId: row.task.id, scope: dispatch.scope })
            .returning();
      return { id: pending.id, task: row.task.num, delivery: row.delivery };
    });
    if (!reserved) continue;
    try {
      await send(reserved);
      await db
        .update(s.workerDelivery)
        .set({ deliveredAt: now.toISOString() })
        .where(eq(s.workerDelivery.id, reserved.id));
    } catch {
      // The persisted retry uses the same notification ID.
    }
  }
}
