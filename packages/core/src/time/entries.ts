import { createHash } from "node:crypto";
import {
  and,
  desc,
  eq,
  gt,
  inArray,
  isNotNull,
  isNull,
  lt,
  or,
  sql,
} from "drizzle-orm";
import { z } from "zod";
import * as s from "../db/schema.ts";
import { found, timeAfterNowHint, validation } from "../errors.ts";
import type { OpContext } from "../ops/define.ts";
import {
  actorRef,
  getProject,
  getTask,
  projectRef,
  taskRef,
} from "../ops/fields.ts";
import { fieldLimits } from "../text-limits.ts";
import { type Entry, type Settings, subject } from "./access.ts";
import { elapsed, iso, spanEnd, timezone } from "./calendar.ts";
import { clientRef, getClient } from "./master.ts";

export const description = z
  .string()
  .trim()
  .max(fieldLimits.timeDescription)
  .describe("Short description of the work.");

const array = <T extends z.ZodType>(item: T, description: string) =>
  z
    .union([z.array(item).min(1).max(500), item])
    .transform((value) => (Array.isArray(value) ? value : [value]))
    .optional()
    .describe(description);
export const filterFields = {
  actors: array(actorRef, "Include only these people by handle."),
  projects: array(projectRef, "Include only these projects by slug."),
  clients: array(clientRef, "Include only these clients by name or UUID."),
  tasks: array(taskRef, "Include only these tasks by number."),
  billable: z.boolean().optional().describe("Filter by billable status."),
  invoiced: z.boolean().optional().describe("Filter by invoiced status."),
};
export type Filters = z.infer<z.ZodObject<typeof filterFields>> & {
  tag?: string;
  start?: number;
  end?: number;
  before?: string;
  limit?: number;
  onlyFinished?: boolean;
  taskIds?: string[];
  actorIds?: string[];
  entryIds?: string[];
  invoiceRef?: string;
  onlyRunning?: boolean;
  /** Entries a hand-off holds for an invoice (its task ID). */
  claim?: string;
  /** Leave out entries a hand-off holds. */
  unclaimed?: boolean;
};

export async function getEntry(ctx: OpContext, id: string) {
  const [entry] = await ctx.db
    .select()
    .from(s.timeEntry)
    .where(eq(s.timeEntry.id, id));
  return found(entry, "Time entry");
}
export async function queryEntries(ctx: OpContext, f: Filters = {}) {
  const ids = async <T>(
    refs: T[] | undefined,
    get: (ref: T) => Promise<{ id: string }>,
  ) => refs && (await Promise.all(refs.map(get))).map((row) => row.id);
  const [actors, projects, clients, tasks, before] = await Promise.all([
    f.actorIds ?? ids(f.actors, (ref) => subject(ctx, ref)),
    ids(f.projects, (ref) => getProject(ctx, ref)),
    ids(f.clients, (ref) => getClient(ctx, ref)),
    f.taskIds ?? ids(f.tasks, (ref) => getTask(ctx, ref)),
    f.before ? getEntry(ctx, f.before) : undefined,
  ]);
  return ctx.db
    .select({
      entry: s.timeEntry,
      person: {
        id: s.actor.id,
        handle: s.actor.handle,
        name: s.actor.name,
        removedAt: s.actor.removedAt,
        dailyCapacityMinutes: s.actor.dailyCapacityMinutes,
      },
      email: sql<
        string | null
      >`coalesce(${s.user.email}, ${s.actor.inviteEmail})`,
      project: {
        id: s.project.id,
        slug: s.project.slug,
        name: s.project.name,
        archivedAt: s.project.archivedAt,
        budgetMinutes: s.project.budgetMinutes,
        budgetCents: s.project.budgetCents,
        budgetMonthly: s.project.budgetMonthly,
      },
      client: {
        id: s.client.id,
        name: s.client.name,
        address: s.client.address,
        roundingMinutes: s.client.roundingMinutes,
      },
      task: {
        id: s.task.id,
        num: s.task.num,
        title: s.task.title,
        weight: s.task.weight,
        doneAt: s.task.doneAt,
        trashedAt: s.task.trashedAt,
      },
      week: {
        id: s.timeWeek.id,
        week: s.timeWeek.week,
        state: s.timeWeek.state,
        decidedAt: s.timeWeek.decidedAt,
      },
    })
    .from(s.timeEntry)
    .innerJoin(s.actor, eq(s.timeEntry.actorId, s.actor.id))
    .leftJoin(s.user, eq(s.actor.userId, s.user.id))
    .leftJoin(s.project, eq(s.timeEntry.projectId, s.project.id))
    .leftJoin(s.client, eq(s.project.clientId, s.client.id))
    .leftJoin(s.task, eq(s.timeEntry.taskId, s.task.id))
    .leftJoin(
      s.timeWeek,
      and(
        eq(s.timeEntry.actorId, s.timeWeek.actorId),
        sql`${s.timeWeek.week} = date_trunc('week', timezone(${timezone(ctx)}, ${s.timeEntry.startedAt}))::date`,
      ),
    )
    .where(
      and(
        actors ? inArray(s.timeEntry.actorId, actors) : undefined,
        f.entryIds ? inArray(s.timeEntry.id, f.entryIds) : undefined,
        f.invoiceRef ? eq(s.timeEntry.invoiceRef, f.invoiceRef) : undefined,
        f.claim ? eq(s.timeEntry.invoiceClaim, f.claim) : undefined,
        f.unclaimed ? isNull(s.timeEntry.invoiceClaim) : undefined,
        projects ? inArray(s.timeEntry.projectId, projects) : undefined,
        clients ? inArray(s.project.clientId, clients) : undefined,
        tasks ? inArray(s.timeEntry.taskId, tasks) : undefined,
        f.onlyFinished ? isNotNull(s.timeEntry.endedAt) : undefined,
        f.onlyRunning ? isNull(s.timeEntry.endedAt) : undefined,
        f.billable === undefined
          ? undefined
          : eq(s.timeEntry.billable, f.billable),
        f.invoiced === undefined
          ? undefined
          : f.invoiced
            ? isNotNull(s.timeEntry.invoicedAt)
            : isNull(s.timeEntry.invoicedAt),
        f.tag ? sql`${f.tag} = any(${s.timeEntry.tags})` : undefined,
        f.start === undefined
          ? undefined
          : or(
              gt(s.timeEntry.endedAt, iso(f.start)),
              ctx.now.getTime() > f.start
                ? isNull(s.timeEntry.endedAt)
                : undefined,
            ),
        f.end === undefined ? undefined : lt(s.timeEntry.startedAt, iso(f.end)),
        before
          ? sql`(${s.timeEntry.startedAt}, ${s.timeEntry.id}) < (${before.startedAt}, ${before.id})`
          : undefined,
      ),
    )
    .orderBy(desc(s.timeEntry.startedAt), desc(s.timeEntry.id))
    .limit(f.limit ?? 2147483647);
}
export type EntryRow = Awaited<ReturnType<typeof queryEntries>>[number];

export function calculations(
  ctx: OpContext,
  config: Settings,
  row: EntryRow,
  rounding = true,
  start = Date.parse(row.entry.startedAt),
  end = spanEnd(row.entry, ctx.now),
) {
  const fullStart = Date.parse(row.entry.startedAt);
  const fullEnd = spanEnd(row.entry, ctx.now);
  const actual = elapsed(fullStart, fullEnd);
  const seconds = elapsed(Math.max(start, fullStart), Math.min(end, fullEnd));
  const minutes =
    row.entry.invoiceRoundingMinutes ??
    (rounding ? (row.client?.roundingMinutes ?? config.roundingMinutes) : 0);
  const mode = row.entry.invoiceRoundingMode ?? config.roundingMode;
  const step = minutes * 60;
  const totalRounded =
    row.entry.invoiceBilledSeconds ??
    (step
      ? step *
        (mode === "up" ? Math.ceil(actual / step) : Math.round(actual / step))
      : actual);
  const roundedRatio = (x: number, y: number, denominator: number) =>
    Number(
      (BigInt(x) * BigInt(y) + BigInt(Math.floor(denominator / 2))) /
        BigInt(denominator),
    );
  const totalAmount =
    row.entry.invoiceAmountCents ??
    (row.entry.billable
      ? roundedRatio(totalRounded, row.entry.rateCents ?? 0, 3600)
      : 0);
  const totalCost = roundedRatio(actual, row.entry.costRateCents ?? 0, 3600);
  // Allocate whole-entry cents and billed seconds over clipped ranges, conserving totals.
  const allocate = (total: number) =>
    actual && seconds
      ? roundedRatio(
          total,
          elapsed(fullStart, Math.min(end, fullEnd)),
          actual,
        ) -
        roundedRatio(
          total,
          elapsed(fullStart, Math.max(start, fullStart)),
          actual,
        )
      : 0;
  return {
    seconds,
    billableSeconds: row.entry.billable ? seconds : 0,
    roundedSeconds: allocate(totalRounded),
    amountCents: allocate(totalAmount),
    costCents: allocate(totalCost),
  };
}
/**
 * How an invoice bills these entries: one line per project and rate, the hours
 * to two decimals and the line amount as hours × rate, the way an invoice tool
 * computes it. Each entry's share of its line adds up to the line, so frozen
 * entries, the draft, the attachment and the invoice show the same figures.
 * Entries frozen already keep their figures. The order of the rows does not
 * matter: a cent left over by rounding always goes to the same entry.
 */
export function invoiceFigures(
  ctx: OpContext,
  config: Settings,
  given: EntryRow[],
) {
  const rows = [...given].sort(
    (a, b) =>
      Date.parse(a.entry.startedAt) - Date.parse(b.entry.startedAt) ||
      a.entry.id.localeCompare(b.entry.id),
  );
  type Share = { row: EntryRow; billedSeconds: number; amountCents: number };
  const lines = new Map<
    string,
    {
      project: { slug: string; name: string } | null;
      rateCents: number | null;
      seconds: number;
      billedSeconds: number;
      hours: number;
      amountCents: number;
      shares: Share[];
    }
  >();
  for (const row of rows) {
    if (!row.entry.billable) continue;
    const figures = calculations(ctx, config, row);
    const key = `${row.project?.id ?? ""}:${row.entry.rateCents ?? ""}`;
    const line = lines.get(key) ?? {
      project: row.project
        ? { slug: row.project.slug, name: row.project.name }
        : null,
      rateCents: row.entry.rateCents,
      seconds: 0,
      billedSeconds: 0,
      hours: 0,
      amountCents: 0,
      shares: [],
    };
    line.seconds += figures.seconds;
    line.billedSeconds += figures.roundedSeconds;
    line.shares.push({
      row,
      billedSeconds: figures.roundedSeconds,
      amountCents: figures.amountCents,
    });
    lines.set(key, line);
  }
  const byEntry = new Map<string, Share>();
  for (const line of lines.values()) {
    const hundredths = Math.round(line.billedSeconds / 36);
    line.hours = hundredths / 100;
    if (line.shares.some(({ row }) => row.entry.invoiceAmountCents !== null))
      line.amountCents = line.shares.reduce((sum, x) => sum + x.amountCents, 0);
    else {
      line.amountCents = Math.round((hundredths * (line.rateCents ?? 0)) / 100);
      // Largest remainder by billed time: the shares add up to the line.
      const parts = line.shares.map((share) => {
        const exact = line.billedSeconds
          ? (line.amountCents * share.billedSeconds) / line.billedSeconds
          : 0;
        return { share, cents: Math.floor(exact), rest: exact % 1 };
      });
      let left = line.amountCents - parts.reduce((sum, x) => sum + x.cents, 0);
      for (const part of [...parts].sort((a, b) => b.rest - a.rest))
        part.share.amountCents = part.cents + (left-- > 0 ? 1 : 0);
    }
    for (const share of line.shares) byEntry.set(share.row.entry.id, share);
  }
  const list = [...lines.values()].sort(
    (a, b) =>
      (a.project?.name ?? "").localeCompare(b.project?.name ?? "", "de") ||
      (b.rateCents ?? 0) - (a.rateCents ?? 0),
  );
  return {
    lines: list,
    byEntry,
    totals: {
      hours:
        Math.round(list.reduce((sum, line) => sum + line.hours * 100, 0)) / 100,
      billedSeconds: list.reduce((sum, line) => sum + line.billedSeconds, 0),
      amountCents: list.reduce((sum, line) => sum + line.amountCents, 0),
    },
  };
}
/**
 * A short fingerprint of what these entries record. An approval names the
 * version the owner looked at, so a week changed since cannot slip through.
 */
export function revision(rows: EntryRow[]) {
  const hash = createHash("sha256");
  for (const { entry } of [...rows].sort((a, b) =>
    a.entry.id.localeCompare(b.entry.id),
  ))
    hash.update(
      JSON.stringify([
        entry.id,
        entry.startedAt,
        entry.endedAt,
        entry.projectId,
        entry.taskId,
        entry.description,
        entry.billable,
        entry.tags,
      ]),
    );
  return hash.digest("hex").slice(0, 16);
}
/**
 * What an invoice for these entries bills, as a short fingerprint: the
 * entries, what they record and what each is billed at. A hand-off or a
 * marking names the revision the person looked at, so time added, changed or
 * rerated since cannot be billed unseen.
 */
export function invoiceRevision(
  rows: EntryRow[],
  figures: ReturnType<typeof invoiceFigures>,
  currency: string,
) {
  const hash = createHash("sha256").update(currency).update(revision(rows));
  for (const { entry } of [...rows].sort((a, b) =>
    a.entry.id.localeCompare(b.entry.id),
  )) {
    const share = figures.byEntry.get(entry.id);
    hash.update(
      JSON.stringify([
        entry.id,
        entry.rateCents,
        share?.billedSeconds ?? 0,
        share?.amountCents ?? 0,
      ]),
    );
  }
  return hash.digest("hex").slice(0, 16);
}
/** A project as people without money rights see it: the hours budget, not the money one. */
function withoutMoney(project: EntryRow["project"]) {
  if (!project) return project;
  const { budgetCents: _, ...visible } = project;
  return visible;
}
export function entryView(
  ctx: OpContext,
  config: Settings,
  row: EntryRow,
  money: boolean,
) {
  const {
    rateCents,
    costRateCents,
    importFingerprint: _,
    importRateCents: _importRate,
    importCostRateCents: _importCost,
    invoiceAmountCents,
    ...entry
  } = row.entry;
  const { seconds, roundedSeconds, amountCents, costCents } = calculations(
    ctx,
    config,
    row,
  );
  const client = row.client
    ? { id: row.client.id, name: row.client.name, address: row.client.address }
    : null;
  return {
    ...entry,
    weekId: row.week?.id ?? null,
    startedAt: iso(entry.startedAt),
    endedAt: entry.endedAt ? iso(entry.endedAt) : null,
    person: row.person,
    project: money ? row.project : withoutMoney(row.project),
    client,
    task: row.task,
    week: row.week,
    seconds,
    roundedSeconds,
    ...(money
      ? {
          rateCents,
          costRateCents,
          amountCents,
          costCents,
          invoiceAmountCents,
          currency: config.currency,
        }
      : {}),
  };
}
export async function viewEntries(
  ctx: OpContext,
  entries: Entry[],
  config: Settings,
  money: boolean,
) {
  if (!entries.length) return [];
  const rows = await queryEntries(ctx, {
    entryIds: entries.map((entry) => entry.id),
  });
  const byId = new Map(rows.map((row) => [row.entry.id, row]));
  return entries.map((entry) =>
    entryView(ctx, config, found(byId.get(entry.id), "Time entry"), money),
  );
}
export function validateInterval(
  ctx: OpContext,
  startedAt: string,
  endedAt: string | null,
) {
  const start = Date.parse(startedAt);
  if (
    start > ctx.now.getTime() ||
    (endedAt && Date.parse(endedAt) > ctx.now.getTime())
  )
    validation(
      `Start ${startedAt}${endedAt ? `, end ${endedAt}` : ""}, server time ${ctx.now.toISOString()}.`,
      timeAfterNowHint,
    );
  if (endedAt && Date.parse(endedAt) <= start)
    validation("Choose an end after the start.");
}
