import {
  and,
  eq,
  gt,
  gte,
  isNotNull,
  isNull,
  or,
  type SQLWrapper,
  sql,
} from "drizzle-orm";
import { isAreaOn } from "../areas.ts";
import * as s from "../db/schema.ts";
import type { OpContext, RunContext } from "./define.ts";
import { authorizedRelease } from "./handoff-consent.ts";
import { canSeeRequestTask } from "./request-access.ts";

type Request = typeof s.request.$inferSelect;
export const workerTtl = 40_000;

export function readyWorker(ctx: Pick<OpContext, "now">, agentId: SQLWrapper) {
  return sql`exists(select 1 from ${s.worker} w where w.agent_id = ${agentId} and w.state = 'ready' and cardinality(w.harnesses)>0 and w.last_seen > ${new Date(+ctx.now - workerTtl).toISOString()})`;
}

export async function deliverWorkTask(ctx: RunContext, row: Request) {
  if (
    !row.handoff ||
    // A question is answered in its thread, never as a task.
    row.handoff.form === "question" ||
    // Work for one installation stays there: no worker task another
    // installation could pick up; that session takes it from its feed.
    row.handoff.connectionId ||
    !row.targetId ||
    !row.decision ||
    row.decision === "denied" ||
    row.handoff.workTaskId ||
    row.answeredAt ||
    row.stoppedAt ||
    row.closedAt ||
    row.fallbackAt ||
    Date.parse(row.deadline) <= +ctx.now ||
    !(await isAreaOn(ctx.db, "runner"))
  )
    return row;
  const [recipient] = await ctx.db
    .select()
    .from(s.actor)
    .where(
      and(
        eq(s.actor.id, row.targetId),
        isNull(s.actor.disabledAt),
        readyWorker(ctx, s.actor.id),
        authorizedRelease(ctx.now, row.id),
      ),
    );
  if (
    !recipient ||
    !(await canSeeRequestTask({ ...ctx, actor: recipient }, row.taskId))
  )
    return row;
  const origin = row.taskId
    ? await ctx.db.query.task.findFirst({ where: eq(s.task.id, row.taskId) })
    : null;
  if ((row.taskId && !origin) || origin?.status === "trash") return row;
  // Private-space installations number tasks independently for each owner.
  const privateTo =
    origin && "privateTo" in origin && typeof origin.privateTo === "string"
      ? origin.privateTo
      : null;
  let placement = {};
  if (privateTo) {
    await ctx.db.execute(
      sql`select pg_advisory_xact_lock(hashtext('zack.private_num'), hashtext(${privateTo}))`,
    );
    const [existing] = await ctx.db
      .select({ min: sql<number | null>`min(${s.task.num})` })
      .from(s.task)
      .where(sql`private_to=${privateTo}`);
    placement = { privateTo, num: Math.min(0, existing?.min ?? 0) - 1 };
  }
  const child = await ctx.audit.insert("task", {
    creatorId: row.requesterId,
    assigneeId: row.targetId,
    status: "todo",
    weight: "easy",
    title: Array.from(row.question.question).slice(0, 120).join(""),
    projectId: origin?.projectId,
    side: origin?.side,
    ...placement,
    // A team-visible work record: what to do and when it is done. The why,
    // the request and its result stay behind requestParticipant; the worker
    // gets the request through its dispatch instructions.
    body: row.handoff.evidenceNeeded,
  });
  return ctx.audit.update("request", row, {
    handoff: {
      ...row.handoff,
      workTaskId: child.id,
      workTaskNumber: child.num,
    },
  });
}

export const workTaskId = sql<
  string | null
>`${s.request.handoff}->>'workTaskId'`;
export const workRequestFor = (id: string | SQLWrapper) =>
  sql`${workTaskId} = (${id})::text`;

/** Bind the requesting agent's frozen instructions to the original task and project. */
export function releasedHandoff(now: Date, runId?: string) {
  return sql`exists(
    select 1 from ${s.request} r
    join ${s.actor} recipient on recipient.id=r.target_id
    join ${s.actor} owner on owner.id=recipient.owner_id
    left join ${s.task} origin on origin.id=r.task_id
    where r.handoff->>'workTaskId'=${s.task.id}::text and r.target_id=${s.task.assigneeId}
      and r.requester_id=${s.task.creatorId} and ${authorizedRelease(now, sql`r.id`, runId)}
      and (owner.id<>r.owner_id or coalesce(owner.autonomy_preset,'safe')<>'approval')
      and origin.status is distinct from 'trash' and origin.project_id is not distinct from ${s.task.projectId}
  )`;
}

/** A delivered answer belongs to this run only if its receiver delivered it during the run. */
export function handoffRunRequest(
  ctx: RunContext,
  run: Pick<
    typeof s.agentRun.$inferSelect,
    "taskId" | "agentId" | "firstLaunchedAt" | "createdAt"
  >,
  requestId: string,
) {
  return ctx.db.query.request.findFirst({
    where: and(
      eq(s.request.id, requestId),
      workRequestFor(run.taskId),
      eq(s.request.targetId, run.agentId),
      isNull(s.request.closedAt),
      isNull(s.request.stoppedAt),
      isNull(s.request.fallbackAt),
      or(
        and(
          isNull(s.request.answeredAt),
          gt(s.request.deadline, ctx.now.toISOString()),
        ),
        and(
          isNotNull(s.request.evidence),
          gte(s.request.answeredAt, run.firstLaunchedAt ?? run.createdAt),
        ),
      ),
    ),
  });
}
