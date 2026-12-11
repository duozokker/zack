import type { Language } from "@zack/i18n";
import { and, desc, eq, gte, lt, sql } from "drizzle-orm";
import type { Db } from "../db/index.ts";
import * as s from "../db/schema.ts";
import {
  formatAiDollars,
  formatNoticeEntry,
  type NoticeEntry,
} from "../inbox-copy.ts";
import type { AiJob, AiTier } from "./jobs.ts";
import { workspaceSettings } from "./models.ts";
import { noticeOwners } from "./notice.ts";
import { costMicros, type TokenUsage } from "./prices.ts";

/** Share of the budget after which the owner is told once per month. */
export const softShare = 0.8;
const zone = () => process.env.ZACK_TZ ?? "Europe/Berlin";

/** Start of the calendar month in the workspace time zone. */
export function monthStart(now: Date, offset = 0) {
  return sql`((date_trunc('month', ${now.toISOString()}::timestamptz at time zone ${zone()}) + ${`${offset} month`}::interval) at time zone ${zone()})`;
}
export function monthKey(now: Date) {
  return new Intl.DateTimeFormat("sv-SE", {
    timeZone: zone(),
    year: "numeric",
    month: "2-digit",
  }).format(now);
}

export function dollars(micros: number, language: Language) {
  return formatAiDollars(micros, language);
}

/** Spent in the month of `now` in micro-dollars, running calls at their upper bound. */
export async function spentThisMonth(db: Db, now: Date) {
  const [row] = await db
    .select({
      micros: sql<number>`coalesce(sum(${s.aiUsage.costMicros}), 0)`.mapWith(
        Number,
      ),
    })
    .from(s.aiUsage)
    .where(
      and(
        gte(s.aiUsage.at, monthStart(now)),
        lt(s.aiUsage.at, monthStart(now, 1)),
      ),
    );
  return row?.micros ?? 0;
}

/** For the owners' notice only; shared surfaces get a sentence without amounts. */
export function budgetExhausted(
  spent: number,
  budgetCents: number,
  language: Language,
) {
  return formatNoticeEntry(
    { kind: "ai_budget_hard", spentMicros: spent, budgetCents },
    language,
  );
}

/** A reserved call. `at` fixes its month for settlement and notices. */
export type Reservation = { id: string; micros: number; at: Date };

/**
 * Reserves the upper-bound cost of one call. Reservations are taken one at a
 * time under a lock, and a running call counts with its upper bound, so jobs
 * in parallel can never spend more than the budget together. The month is
 * chosen once, under the lock (from the database clock unless a test passes
 * `now`). Returns the German reason when the budget does not cover the call.
 */
export async function reserve(
  db: Db,
  {
    job,
    tier,
    model,
    micros,
    sourceId,
    now,
  }: {
    job: AiJob;
    tier: AiTier;
    model: string;
    micros: number;
    sourceId?: string;
    now?: Date;
  },
): Promise<Reservation | { refused: string; at: Date }> {
  const outcome = await db.transaction(
    async (
      tx,
    ): Promise<
      | Reservation
      | { refused: string; at: Date; spent: number; budgetCents: number }
    > => {
      await tx.execute(sql`select pg_advisory_xact_lock(60217010)`);
      const { aiBudgetCents } = await workspaceSettings(tx);
      const at = now ?? (await databaseNow(tx));
      const spent = await spentThisMonth(tx, at);
      if (spent + micros > aiBudgetCents * 10_000)
        return {
          // Never shown: people get the notice from `tellOnce` in their language.
          refused: budgetExhausted(spent, aiBudgetCents, "en"),
          at,
          spent,
          budgetCents: aiBudgetCents,
        };
      const [row] = await tx
        .insert(s.aiUsage)
        .values({
          at: at.toISOString(),
          job,
          tier,
          model,
          costMicros: micros,
          sourceId,
        })
        .returning({ id: s.aiUsage.id });
      return { id: row.id, micros, at };
    },
  );
  if ("refused" in outcome)
    await tellOnce(db, outcome.at, "hard", {
      kind: "ai_budget_hard",
      spentMicros: outcome.spent,
      budgetCents: outcome.budgetCents,
    });
  return outcome;
}

/**
 * The database clock as it is now, after the lock is held: now() would be
 * the transaction's start, which can lie in the previous month.
 */
async function databaseNow(db: Db) {
  const [row] = await db
    .select({ now: sql<string>`clock_timestamp()::text` })
    .from(s.workspaceSetting)
    .limit(1);
  return new Date(row?.now ?? Date.now());
}

/**
 * Books a finished call. With a reply, its real cost. `released` when
 * Anthropic answered with an error (nothing billed). `estimated` when the
 * outcome is unknown (timeout, lost connection, cancellation): the upper
 * bound stays booked, because the request may have been processed.
 */
export async function settle(
  db: Db,
  reservation: Reservation,
  outcome:
    | { model: string; usage: TokenUsage }
    | { status: "released" | "estimated" },
) {
  const cost =
    "usage" in outcome
      ? costMicros(outcome.model, outcome.usage)
      : outcome.status === "released"
        ? 0
        : reservation.micros;
  await db
    .update(s.aiUsage)
    .set(
      "usage" in outcome
        ? {
            model: outcome.model,
            status: "done",
            inputTokens: outcome.usage.input_tokens,
            cacheReadTokens: outcome.usage.cache_read_input_tokens ?? 0,
            cacheWriteTokens: outcome.usage.cache_creation_input_tokens ?? 0,
            outputTokens: outcome.usage.output_tokens,
            costMicros: cost,
          }
        : { status: outcome.status, costMicros: cost },
    )
    .where(eq(s.aiUsage.id, reservation.id));
  const { aiBudgetCents } = await workspaceSettings(db);
  const spent = await spentThisMonth(db, reservation.at);
  if (aiBudgetCents > 0 && spent >= aiBudgetCents * 10_000 * softShare)
    await tellOnce(db, reservation.at, "soft", {
      kind: "ai_budget_soft",
      spentMicros: spent,
      budgetCents: aiBudgetCents,
    });
  return cost;
}

/** Recorded right before the request leaves; from here the outcome may be unknown. */
export async function markSent(db: Db, reservation: Reservation) {
  await db
    .update(s.aiUsage)
    .set({ status: "sent" })
    .where(eq(s.aiUsage.id, reservation.id));
}

/** Longer than any call can run (two-minute timeout, no SDK retries). */
export const staleAfter = 60 * 60_000;

/**
 * Reservations a crashed process never settled. One that was never sent
 * cost nothing and is released; one that was sent has an unknown outcome
 * and stays booked at the upper bound. Runs on start and every minute with
 * the source resume.
 */
export async function settleStale(db: Db, now = new Date()) {
  const old = lt(
    s.aiUsage.at,
    new Date(now.getTime() - staleAfter).toISOString(),
  );
  await db
    .update(s.aiUsage)
    .set({ status: "released", costMicros: 0 })
    .where(and(eq(s.aiUsage.status, "reserved"), old));
  await db
    .update(s.aiUsage)
    .set({ status: "estimated" })
    .where(and(eq(s.aiUsage.status, "sent"), old));
}

/** One notice per kind and month; the marker never moves back to an older month. */
async function tellOnce(
  db: Db,
  now: Date,
  kind: "soft" | "hard",
  notice: NoticeEntry,
) {
  const month = monthKey(now);
  const claimed = await db
    .update(s.workspaceSetting)
    .set({
      aiNotices: sql`${s.workspaceSetting.aiNotices} || jsonb_build_object(${kind}::text, ${month}::text)`,
    })
    .where(
      and(
        eq(s.workspaceSetting.id, s.workspaceSettingId),
        sql`coalesce(${s.workspaceSetting.aiNotices}->>${kind}::text, '') < ${month}`,
      ),
    )
    .returning({ id: s.workspaceSetting.id });
  if (claimed.length) await noticeOwners(db, notice, now);
}

/** This month's spend per job, most expensive first. */
export async function spendByJob(db: Db, now: Date) {
  return db
    .select({
      job: s.aiUsage.job,
      tier: sql<AiTier>`max(${s.aiUsage.tier})`,
      calls:
        sql<number>`count(*) filter (where ${s.aiUsage.status} = 'done')`.mapWith(
          Number,
        ),
      failed:
        sql<number>`count(*) filter (where ${s.aiUsage.status} in ('released', 'estimated'))`.mapWith(
          Number,
        ),
      micros: sql<number>`sum(${s.aiUsage.costMicros})`.mapWith(Number),
      models: sql<string[]>`array_agg(distinct ${s.aiUsage.model})`,
    })
    .from(s.aiUsage)
    .where(gte(s.aiUsage.at, monthStart(now)))
    .groupBy(s.aiUsage.job)
    .orderBy(desc(sql`sum(${s.aiUsage.costMicros})`));
}
