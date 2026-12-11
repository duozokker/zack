import { eq, type SQL, sql } from "drizzle-orm";
import * as s from "../db/schema.ts";
import { conflict, forbidden, found, validation } from "../errors.ts";
import type { Actor, OpContext } from "../ops/define.ts";
import { getActor } from "../ops/fields.ts";
import { dayAt, monday, timezone } from "./calendar.ts";

export type Entry = typeof s.timeEntry.$inferSelect;
export type Settings = typeof s.timeSettings.$inferSelect;
export type Project = typeof s.project.$inferSelect;
export type Client = typeof s.client.$inferSelect;
export type Week = typeof s.timeWeek.$inferSelect;

export async function humanActor(ctx: OpContext) {
  if (ctx.actor.kind === "human") return ctx.actor;
  const [person] = await ctx.db
    .select()
    .from(s.actor)
    .where(eq(s.actor.id, ctx.actor.ownerId ?? ctx.actor.id));
  if (person?.kind !== "human" || person.disabledAt)
    forbidden("Use an agent with an active human owner.");
  return person;
}
export const isTimeOwner = async (ctx: OpContext) =>
  (await humanActor(ctx)).role === "owner";
/**
 * Time records that belong to one person. Only that person, their agents and
 * the workspace owners read them (time.absence_list, time.preferences) or
 * revert them; the same goes for the person's time cards in the Inbox.
 */
export const personalTimeEntities = [
  "time_preference",
  "time_favourite",
  "time_absence",
  "time_runaway_alert",
  "time_suggestion_dismissal",
];
/** Whether the caller may read this person's personal time records. */
export async function readsPersonalTime(ctx: OpContext, actorId: string) {
  const me = await humanActor(ctx);
  return me.role === "owner" || me.id === actorId;
}
/** The same rule as a filter over the audit trail, for callers who are not owners. */
export async function personalTimeFilter(
  ctx: OpContext,
): Promise<SQL | undefined> {
  const me = await humanActor(ctx);
  if (me.role === "owner") return undefined;
  const entities = sql.join(
    personalTimeEntities.map((entity) => sql`${entity}`),
    sql`, `,
  );
  return sql`not (
    (${s.event.entity}::text in (${entities})
      or (${s.event.entity} = 'inbox_item'
        and coalesce(${s.event.after}->>'kind', ${s.event.before}->>'kind') like 'time\_%'))
    and coalesce(${s.event.after}->>'actorId', ${s.event.before}->>'actorId') is distinct from ${me.id}
  )`;
}
export async function timeOwner(ctx: OpContext) {
  if (!(await isTimeOwner(ctx)))
    forbidden("Ask the workspace owner to perform this operation.");
}
export async function subject(
  ctx: OpContext,
  handle?: string,
  write = false,
  allowFormer = false,
) {
  const own = await humanActor(ctx);
  const person =
    handle === undefined ? own : await getActor(ctx, handle, false);
  if (person.kind !== "human") validation("Choose the handle of a human.");
  if (write && person.removedAt && !allowFormer)
    forbidden(
      "This person has been removed. Restore their access before recording new time.",
    );
  if (write && own.id !== person.id && own.role !== "owner")
    forbidden("Ask the workspace owner to change another person's time.");
  return person;
}
export async function settings(ctx: OpContext) {
  const [row] = await ctx.db.select().from(s.timeSettings);
  return found(row, "Time settings");
}
export function rates(
  config: Settings,
  person: Actor,
  project: Project | null,
) {
  return {
    rateCents:
      project?.hourlyRateCents ??
      person.hourlyRateCents ??
      config.defaultRateCents,
    costRateCents: person.costRateCents,
  };
}
export async function entryActor(ctx: OpContext, actorId: string) {
  const [person] = await ctx.db
    .select()
    .from(s.actor)
    .where(eq(s.actor.id, actorId));
  return found(person, "Person");
}
/** What decides whether recorded time may still change. */
type Protected = Pick<
  Entry,
  "actorId" | "startedAt" | "endedAt" | "invoiceRef"
> & { invoiceClaim?: string | null };
export async function checkEditable(
  ctx: OpContext,
  entry: Protected,
  config: Settings,
) {
  const own = await humanActor(ctx);
  if (own.id !== entry.actorId && own.role !== "owner")
    forbidden("Ask the workspace owner to change another person's time.");
  const reason = await frozenReason(ctx, entry, config);
  if (reason) conflict(reason);
}
export async function frozenReason(
  ctx: OpContext,
  entry: Protected,
  config: Settings,
) {
  return (await frozenTime(ctx, entry, config))[0]?.message ?? null;
}

export async function frozenTime(
  ctx: OpContext,
  entry: Protected,
  config: Settings,
) {
  const reasons: {
    message: string;
    op: string;
    input: Record<string, unknown>;
  }[] = [];
  if (entry.invoiceRef)
    reasons.push({
      message: `Time is frozen by invoice ${entry.invoiceRef}. Remove the invoice reference with time.uninvoice before editing.`,
      op: "time.uninvoice",
      input: { ref: entry.invoiceRef },
    });
  else if (entry.invoiceClaim) {
    const task = await ctx.db.query.task.findFirst({
      where: (t, { eq }) => eq(t.id, entry.invoiceClaim as string),
    });
    const claim = task ? `Z-${task.num}` : entry.invoiceClaim;
    reasons.push({
      message: `Time is held for the invoice handed off in ${claim}. Finish it with time.invoice or release it with time.uninvoice before editing.`,
      op: "time.uninvoice",
      input: { claim },
    });
  }
  const zone = timezone(ctx);
  const start = Date.parse(entry.startedAt);
  const end = entry.endedAt ? Date.parse(entry.endedAt) : ctx.now.getTime();
  const day = dayAt(start, zone);
  if (config.lockedUntil && day <= config.lockedUntil)
    reasons.push({
      message: `Time is locked through ${config.lockedUntil}. Move or clear the lock date with time.settings_update before editing.`,
      op: "time.settings_update",
      input: { lockedUntil: null },
    });
  const weeks = await ctx.db.query.timeWeek.findMany({
    where: (w, { and, eq, gte, lte }) =>
      and(
        eq(w.actorId, entry.actorId),
        eq(w.state, "approved"),
        gte(w.week, monday(day)),
        lte(w.week, monday(dayAt(Math.max(start, end - 1), zone))),
      ),
  });
  if (weeks.length) {
    const person = await entryActor(ctx, entry.actorId);
    for (const { week } of weeks)
      reasons.push({
        message: `The week of ${week} is approved. Reopen it with time.reopen before editing.`,
        op: "time.reopen",
        input: { actor: person.handle, week },
      });
  }
  return reasons;
}

export async function linkedWeek(
  ctx: OpContext,
  actorId: string,
  startedAt: string,
) {
  const date = monday(dayAt(startedAt, timezone(ctx)));
  return (
    (
      await ctx.db.query.timeWeek.findFirst({
        where: (w, { and, eq }) =>
          and(eq(w.actorId, actorId), eq(w.week, date)),
      })
    )?.id ?? null
  );
}

export async function checkTimeChange(
  ctx: OpContext,
  change: s.Change,
  config: Settings,
) {
  const entry = await ctx.db.query.timeEntry.findFirst({
    where: (e, { eq }) => eq(e.id, change.id),
  });
  if (entry) await checkEditable(ctx, entry, config);
  for (const snapshot of [change.before, change.after]) {
    if (!snapshot) continue;
    await checkEditable(
      ctx,
      {
        actorId: String(snapshot.actorId),
        startedAt: String(snapshot.startedAt),
        endedAt: snapshot.endedAt ? String(snapshot.endedAt) : null,
        invoiceRef: snapshot.invoiceRef ? String(snapshot.invoiceRef) : null,
      },
      config,
    );
  }
}
