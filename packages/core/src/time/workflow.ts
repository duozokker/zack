import { and, desc, eq, isNotNull, isNull, max, sum } from "drizzle-orm";
import { z } from "zod";
import * as s from "../db/schema.ts";
import { conflict, found, validation } from "../errors.ts";
import { defineOp, type RunContext } from "../ops/define.ts";
import { blocked, counted, Deletion, dryRun } from "../ops/deletion.ts";
import {
  actorRef,
  getTask,
  owner,
  projectRef,
  recordId,
  stamp,
  taskRef,
} from "../ops/fields.ts";
import { fieldLimits } from "../text-limits.ts";
import {
  entryActor,
  frozenTime,
  humanActor,
  rates,
  settings,
  subject,
  timeOwner,
} from "./access.ts";
import { checkProjectBudgets } from "./budgets.ts";
import {
  dayAt,
  iso,
  midnight,
  monday,
  plusDays,
  range,
  timeBound,
  timezone,
} from "./calendar.ts";
import { protectTime } from "./deletion.ts";
import {
  getEntry,
  invoiceFigures,
  invoiceRevision,
  queryEntries,
  revision,
} from "./entries.ts";
import { assertMonday, findWeek, weekDate } from "./grid.ts";
import { clientRef } from "./master.ts";
import { projectById } from "./mutations.ts";

const personWeek = { actor: actorRef, week: weekDate };
async function weekRows(ctx: RunContext, actorId: string, week: string) {
  assertMonday(week);
  const zone = timezone(ctx);
  return queryEntries(ctx, {
    actorIds: [actorId],
    start: midnight(week, zone),
    end: midnight(plusDays(week, 7), zone),
  });
}
async function clearWeekCards(ctx: RunContext, weekId: string, action: string) {
  const items = await ctx.db
    .select()
    .from(s.inboxItem)
    .where(
      and(eq(s.inboxItem.timeWeekId, weekId), isNull(s.inboxItem.clearedAt)),
    );
  for (const item of items)
    await ctx.audit.update("inbox_item", item, {
      clearedAt: stamp(ctx),
      action,
    });
}
const submit = defineOp({
  name: "time.submit",
  kind: "write",
  summary: "Submit your timesheet week for approval.",
  positional: ["week"],
  input: z.strictObject({ week: weekDate }),
  async handler(ctx, { week }) {
    assertMonday(week);
    const person = await humanActor(ctx);
    const old = await findWeek(ctx, person.id, week);
    if (old?.state === "submitted") return old;
    if (old?.state === "approved")
      conflict("This week is approved. Ask the owner to reopen it.");
    if (week > monday(dayAt(ctx.now, timezone(ctx))))
      validation("Choose the current week or an earlier week.");
    const entries = await weekRows(ctx, person.id, week);
    if (entries.some(({ entry }) => !entry.endedAt))
      conflict("Stop the week's running timer before submitting.");
    const config = await settings(ctx);
    const loose = entries.filter(({ entry }) => !entry.projectId);
    if (config.requireProject && loose.length)
      validation(
        `Give ${loose.length === 1 ? "one entry" : `${loose.length} entries`} a project before submitting the week.`,
        "Use time.bulk_update with the entry IDs and a project slug, then submit again.",
      );
    const values = {
      state: "submitted" as const,
      submittedAt: stamp(ctx),
      decidedAt: null,
      decidedBy: null,
      note: null,
    };
    const saved = old
      ? await ctx.audit.update("time_week", old, values)
      : await ctx.audit.insert("time_week", {
          ...values,
          actorId: person.id,
          week,
        });
    await clearWeekCards(ctx, saved.id, "submitted");
    const owners = await ctx.db
      .select({ id: s.actor.id })
      .from(s.actor)
      .where(
        and(
          eq(s.actor.role, "owner"),
          eq(s.actor.kind, "human"),
          isNull(s.actor.disabledAt),
        ),
      );
    for (const owner of owners)
      await ctx.audit.insert("inbox_item", {
        kind: "time_submitted",
        actorId: owner.id,
        timeWeekId: saved.id,
        title: `Woche von ${person.name} freigeben`,
      });
    return saved;
  },
});
async function decide(
  ctx: RunContext,
  actor: string,
  week: string,
  state: "approved" | "rejected" | "open",
  note?: string,
  seen?: string,
) {
  await timeOwner(ctx);
  assertMonday(week);
  const person = await subject(ctx, actor, true, true);
  const old = await findWeek(ctx, person.id, week);
  if (!old) conflict("Submit this week before deciding it.");
  if (state !== "open" && old.state !== "submitted")
    conflict("Choose a submitted week.");
  if (old.state === state) return old;
  if (state === "approved") {
    const rows = await weekRows(ctx, person.id, week);
    if (rows.some(({ entry }) => !entry.endedAt))
      conflict("Stop the week's running timer before approving.");
    if (seen && seen !== revision(rows))
      conflict(
        "The week changed after you looked at it. Look at it again before approving.",
      );
  }
  const saved = await ctx.audit.update("time_week", old, {
    state,
    note: note ?? null,
    submittedAt: state === "open" ? null : old.submittedAt,
    decidedBy: state === "open" ? null : ctx.actor.id,
    decidedAt: state === "open" ? null : stamp(ctx),
  });
  await clearWeekCards(ctx, old.id, state);
  if (state === "rejected")
    await ctx.audit.insert("inbox_item", {
      kind: "time_rejected",
      actorId: person.id,
      timeWeekId: saved.id,
      title: `Woche vom ${week} abgelehnt`,
    });
  return saved;
}
const approve = defineOp({
  name: "time.approve",
  mcp: "code-only",
  kind: "write",
  summary: "Approve and freeze a submitted week.",
  positional: ["actor", "week"],
  input: z.strictObject({
    ...personWeek,
    revision: z
      .string()
      .max(64)
      .optional()
      .describe(
        "The week's revision from time.week or time.audit; approval fails if the week changed since.",
      ),
  }),
  handler: (ctx, { actor, week, revision: seen }) =>
    decide(ctx, actor, week, "approved", undefined, seen),
});
const reject = defineOp({
  name: "time.reject",
  mcp: "code-only",
  kind: "write",
  summary: "Reject a submitted week with a note.",
  positional: ["actor", "week"],
  input: z.strictObject({
    ...personWeek,
    note: z
      .string()
      .trim()
      .min(1)
      .max(fieldLimits.timeRejectNote)
      .describe("Reason for rejection."),
  }),
  handler: (ctx, { actor, week, note }) =>
    decide(ctx, actor, week, "rejected", note),
});
const reopen = defineOp({
  name: "time.reopen",
  mcp: "code-only",
  kind: "write",
  summary: "Reopen a timesheet week.",
  positional: ["actor", "week"],
  input: z.strictObject(personWeek),
  handler: (ctx, { actor, week }) => decide(ctx, actor, week, "open"),
});

export const periodFields = { from: timeBound, to: timeBound };
export function period(ctx: RunContext, from: string, to: string) {
  const bounds = range(timezone(ctx), from, to);
  return { start: Number(bounds.start), end: Number(bounds.end) };
}
const invoiceRef = z
  .string()
  .trim()
  .min(1)
  .max(fieldLimits.invoiceRef)
  .describe("Invoice reference.");
const ids = z
  .array(recordId)
  .min(1)
  .max(500)
  .optional()
  .describe("Explicit time entry UUIDs.");
const claim = taskRef.describe(
  "The hand-off task (Z-12) that holds the entries for this invoice.",
);
const invoice = defineOp({
  name: "time.invoice",
  mcp: "code-only",
  kind: "write",
  summary:
    "Mark finished billable entries as invoiced, at the figures time.invoice_draft showed for them.",
  positional: ["ref"],
  input: z.strictObject({
    ref: invoiceRef,
    claim: claim.optional(),
    ids,
    from: timeBound.optional(),
    to: timeBound.optional(),
    client: clientRef.optional(),
    project: projectRef.optional(),
    revision: z
      .string()
      .max(64)
      .describe(
        "The revision time.invoice_draft gave for exactly these entries (its afterwards input has it). If they changed since, the call fails: read the draft again.",
      ),
    amountCents: z
      .number()
      .int()
      .nonnegative()
      .optional()
      .describe(
        "The net total you checked, e.g. from time.invoice_draft; the call fails if the entries add up to something else.",
      ),
  }),
  async handler(
    ctx,
    { ref, claim, ids, from, to, client, project, revision: seen, amountCents },
  ) {
    await timeOwner(ctx);
    if (
      claim
        ? ids || from || to || client || project
        : ids
          ? from || to || client || project
          : !from || !to
    )
      validation(
        "Pass a hand-off task, entry IDs, or a from and to range with optional client or project.",
      );
    const bounds = from && to ? period(ctx, from, to) : undefined;
    const holder = claim ? await getTask(ctx, claim) : undefined;
    const config = await settings(ctx);
    const rows = await queryEntries(
      ctx,
      holder
        ? { claim: holder.id }
        : ids
          ? { entryIds: ids }
          : {
              ...bounds,
              clients: client ? [client] : undefined,
              projects: project ? [project] : undefined,
              billable: true,
              invoiced: false,
              onlyFinished: true,
              unclaimed: true,
            },
    );
    if (ids) {
      // One query for all IDs; an ID it lacks gets the usual not-found.
      const listed = new Set(rows.map(({ entry }) => entry.id));
      const absent = ids.find((id) => !listed.has(id));
      if (absent) await getEntry(ctx, absent);
    }
    if (holder && !rows.length)
      conflict(`Z-${holder.num} holds no entries that wait for an invoice.`);
    // The figures frozen below are the ones the draft showed for these rows.
    const figures = invoiceFigures(ctx, config, rows);
    if (invoiceRevision(rows, figures, config.currency) !== seen)
      conflict(
        "These entries changed after you looked at them. Read time.invoice_draft for them again before invoicing.",
      );
    const open = rows.filter(({ entry }) => entry.invoiceRef !== ref);
    for (const { entry } of open) {
      if (!entry.endedAt || !entry.billable || entry.invoiceRef)
        conflict("Choose finished, billable, uninvoiced entries.");
      if (!holder && entry.invoiceClaim)
        conflict(
          "A hand-off holds some of these entries. Invoice them with its claim, or release them with time.uninvoice.",
        );
      if (
        bounds &&
        (Date.parse(entry.startedAt) < bounds.start ||
          Date.parse(entry.endedAt) > bounds.end)
      )
        conflict(
          "The range cuts through an entry. Split the entry or expand the range before invoicing.",
        );
    }
    // An invoice written from the draft needs every rate; a plain marking
    // (the amounts live elsewhere) may still freeze entries without one.
    const unrated = open.filter(({ entry }) => entry.rateCents === null);
    if ((holder || amountCents !== undefined) && unrated.length)
      conflict(
        `${unrated.length === 1 ? "One entry has" : `${unrated.length} entries have`} no rate. Set the project's hourly rate, then fill the gaps with time.rerate before invoicing.`,
      );
    if (amountCents !== undefined && figures.totals.amountCents !== amountCents)
      conflict(
        "These entries no longer add up to the total you checked. Look at the draft again before invoicing.",
      );
    const changed = [];
    for (const row of open) {
      const { entry } = row;
      const share = figures.byEntry.get(entry.id);
      await ctx.audit.update("time_entry", entry, {
        invoiceBilledSeconds: share?.billedSeconds ?? 0,
        invoiceAmountCents: share?.amountCents ?? 0,
        invoiceRoundingMinutes:
          entry.invoiceRoundingMinutes ??
          row.client?.roundingMinutes ??
          config.roundingMinutes,
        invoiceRoundingMode: entry.invoiceRoundingMode ?? config.roundingMode,
        invoiceRef: ref,
        invoicedAt: stamp(ctx),
        invoiceClaim: null,
      });
      changed.push(entry.id);
    }
    return { ref, ids: changed, count: changed.length };
  },
});
const released = {
  invoiceClaim: null,
  invoiceBilledSeconds: null,
  invoiceAmountCents: null,
  invoiceRoundingMinutes: null,
  invoiceRoundingMode: null,
} as const;
const uninvoice = defineOp({
  name: "time.uninvoice",
  mcp: "code-only",
  kind: "destructive",
  summary:
    "Remove an invoice reference from recorded time, or release entries a hand-off holds.",
  positional: ["ref"],
  input: z.strictObject({
    ref: invoiceRef.optional(),
    claim: claim.optional(),
    ids,
  }),
  async handler(ctx, { ref, claim, ids }) {
    await timeOwner(ctx);
    if ([ref, claim, ids].filter(Boolean).length !== 1)
      validation("Pass an invoice reference, a hand-off task or entry IDs.");
    const holder = claim ? await getTask(ctx, claim) : undefined;
    const entries = ids
      ? await Promise.all([...new Set(ids)].map((id) => getEntry(ctx, id)))
      : await ctx.db
          .select()
          .from(s.timeEntry)
          .where(
            holder
              ? and(
                  eq(s.timeEntry.invoiceClaim, holder.id),
                  isNull(s.timeEntry.invoicedAt),
                )
              : eq(s.timeEntry.invoiceRef, ref as string),
          );
    const changed = [];
    for (const entry of entries) {
      if (entry.invoicedAt)
        await ctx.audit.update("time_entry", entry, {
          ...released,
          invoiceRef: null,
          invoicedAt: null,
        });
      else if (entry.invoiceClaim)
        await ctx.audit.update("time_entry", entry, released);
      else continue;
      changed.push(entry.id);
    }
    return {
      ref: ref ?? null,
      claim: holder ? `Z-${holder.num}` : null,
      ids: changed,
      count: changed.length,
    };
  },
});
const invoices = defineOp({
  name: "time.invoices",
  mcp: "code-only",
  kind: "read",
  summary: "List complete frozen totals by invoice reference.",
  input: z.strictObject({}),
  async handler(ctx) {
    await timeOwner(ctx);
    const latest = max(s.timeEntry.invoicedAt);
    const rows = await ctx.db
      .select({
        ref: s.timeEntry.invoiceRef,
        invoicedAt: latest,
        amount: sum(s.timeEntry.invoiceAmountCents),
      })
      .from(s.timeEntry)
      .where(isNotNull(s.timeEntry.invoiceRef))
      .groupBy(s.timeEntry.invoiceRef)
      .orderBy(desc(latest), s.timeEntry.invoiceRef);
    return rows.flatMap(({ ref, invoicedAt, amount }) =>
      ref && invoicedAt
        ? [{ ref, invoicedAt: iso(invoicedAt), amountCents: Number(amount) }]
        : [],
    );
  },
});
const rerate = defineOp({
  name: "time.rerate",
  mcp: "code-only",
  kind: "write",
  summary: "Apply current rates to completed uninvoiced entries.",
  input: z.strictObject({
    ...periodFields,
    project: projectRef.optional(),
    actor: actorRef.optional(),
  }),
  async handler(ctx, { from, to, project, actor }) {
    await timeOwner(ctx);
    const config = await settings(ctx);
    const rows = await queryEntries(ctx, {
      ...period(ctx, from, to),
      projects: project ? [project] : undefined,
      actors: actor ? [actor] : undefined,
      invoiced: false,
      onlyFinished: true,
    });
    const ids: string[] = [];
    for (const { entry } of rows) {
      // A hand-off holds its entries at the figures it gave the agent.
      if (entry.invoiceClaim) continue;
      const current = rates(
        config,
        await entryActor(ctx, entry.actorId),
        await projectById(ctx, entry.projectId),
      );
      if (
        entry.rateCents === current.rateCents &&
        entry.costRateCents === current.costRateCents
      )
        continue;
      // Approval covers the hours. A rate that was missing may still be
      // filled in, so the week need not be reopened to invoice it.
      const reason = (await frozenTime(ctx, entry, config)).find(
        ({ op }) => entry.rateCents !== null || op !== "time.reopen",
      );
      if (reason) conflict(reason.message);
      await ctx.audit.update("time_entry", entry, {
        ...current,
        updatedAt: stamp(ctx),
      });
      ids.push(entry.id);
    }
    const affectedProjects = [
      ...new Set(
        rows
          .filter(({ entry }) => ids.includes(entry.id) && entry.projectId)
          .map(({ entry }) => entry.projectId as string),
      ),
    ];
    if (affectedProjects.length) {
      await checkProjectBudgets(ctx, affectedProjects);
    }
    return { ids, count: ids.length };
  },
});
const deleteWeek = defineOp({
  name: "time.week_delete",
  mcp: "code-only",
  kind: "destructive",
  summary:
    "Owner only. Delete open or rejected timesheet metadata and retain recorded hours. Preview with dryRun.",
  positional: ["actor", "week"],
  input: z.strictObject({ ...personWeek, dryRun }),
  async handler(ctx, { actor, week, dryRun }) {
    owner(ctx);
    const person = await subject(ctx, actor, true, true);
    const row = found(await findWeek(ctx, person.id, week), "Timesheet week");
    if (row.state === "submitted" || row.state === "approved")
      blocked(
        "Reopen the week before deleting its metadata.",
        [counted("timesheet weeks", [`${actor}: ${week}`])],
        [{ op: "time.reopen", input: { actor, week } }],
      );
    const entries = await ctx.db.query.timeEntry.findMany({
      where: eq(s.timeEntry.weekId, row.id),
    });
    await protectTime(ctx, entries);
    const plan = new Deletion(ctx, row.id, dryRun);
    plan.add(
      "moved",
      "time entries detached from week",
      entries.map(({ id }) => id),
      async () => {
        for (const entry of entries)
          await ctx.audit.update("time_entry", entry, { weekId: null });
      },
    );
    plan.remove(
      "inbox_item",
      await ctx.db.query.inboxItem.findMany({
        where: eq(s.inboxItem.timeWeekId, row.id),
      }),
    );
    plan.remove("time_week", [row], ({ week }) => week);
    return plan.finish(`Deleted timesheet metadata for @${actor}, ${week}.`, {
      entity: "time_week",
      id: row.id,
    });
  },
});
export const workflowOps = [
  submit,
  approve,
  reject,
  reopen,
  deleteWeek,
  invoice,
  uninvoice,
  invoices,
  rerate,
] as const;
