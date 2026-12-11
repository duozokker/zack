import { formatDate, type Language, t } from "@zack/i18n";
import { and, asc, eq, inArray, isNotNull, isNull } from "drizzle-orm";
import { z } from "zod";
import * as s from "../db/schema.ts";
import { conflict, forbidden, validation } from "../errors.ts";
import { resolvedWorkspaceLanguage } from "../language.ts";
import { defineOp, type RunContext } from "../ops/define.ts";
import { actorRef, date, getActor, recordId } from "../ops/fields.ts";
import { createTask } from "../ops/tasks.ts";
import {
  type Client,
  entryActor,
  type Settings,
  settings,
  timeOwner,
} from "./access.ts";
import { dayAt, timezone } from "./calendar.ts";
import {
  type EntryRow,
  getEntry,
  invoiceFigures,
  invoiceRevision,
  queryEntries,
} from "./entries.ts";
import { clientRef, getClient } from "./master.ts";
import { period } from "./workflow.ts";

const shortDate = (day: string, language: Language) =>
  formatDate(language, new Date(day), {
    timeZone: "UTC",
    day: "numeric",
    month: "numeric",
    year: "numeric",
  });
/** One invoice bills at most this many entries, like time.export and time.invoice. */
const most = 500;

type Scope =
  | { client: Client; from?: string; to?: string; ids?: undefined }
  | { ids: string[]; client?: undefined; from?: undefined; to?: undefined };

/**
 * The one set of entries an invoice bills: the entries a hand-off holds for
 * the client, or else its oldest open ones that lie wholly in the range, or
 * exactly the entries someone selected. The draft, its attachment and the
 * final marking all use this set, and its revision names it.
 */
async function invoiceSet(ctx: RunContext, config: Settings, scope: Scope) {
  const { from, to } = scope;
  const zone = timezone(ctx);
  const today = dayAt(ctx.now, zone);
  const [held] = scope.client
    ? await ctx.db
        .select({ claim: s.timeEntry.invoiceClaim })
        .from(s.timeEntry)
        .innerJoin(s.project, eq(s.project.id, s.timeEntry.projectId))
        .where(
          and(
            eq(s.project.clientId, scope.client.id),
            isNotNull(s.timeEntry.invoiceClaim),
            isNull(s.timeEntry.invoicedAt),
          ),
        )
        .orderBy(asc(s.timeEntry.startedAt))
        .limit(1)
    : [];
  let rows: EntryRow[];
  let boundary: string[] = [];
  let remaining = 0;
  if (scope.ids) {
    // One query for the selection; an ID it lacks gets the usual not-found.
    rows = await queryEntries(ctx, { entryIds: scope.ids });
    const listed = new Set(rows.map(({ entry }) => entry.id));
    const absent = scope.ids.find((id) => !listed.has(id));
    if (absent) await getEntry(ctx, absent);
  } else if (held?.claim) rows = await queryEntries(ctx, { claim: held.claim });
  else {
    const bounds = period(ctx, from ?? "2000-01-01", to ?? today);
    const open = await queryEntries(ctx, {
      ...bounds,
      clients: [scope.client.id],
      billable: true,
      invoiced: false,
      onlyFinished: true,
      unclaimed: true,
    });
    const inside = ({ entry }: EntryRow) =>
      Date.parse(entry.startedAt) >= bounds.start &&
      Date.parse(entry.endedAt as string) <= bounds.end;
    // An entry the range cuts through is split or the range widened first.
    boundary = open.filter((row) => !inside(row)).map((row) => row.entry.id);
    const whole = open.filter(inside).reverse();
    rows = whole.slice(0, most);
    remaining = whole.length - rows.length;
  }
  rows.sort(
    (a, b) => Date.parse(a.entry.startedAt) - Date.parse(b.entry.startedAt),
  );
  const days = rows.flatMap((row) => [
    dayAt(Date.parse(row.entry.startedAt), zone),
    dayAt(Date.parse(row.entry.endedAt as string) - 1, zone),
  ]);
  days.sort();
  const fromDay = (!held && from) || days[0] || to || today;
  const toDay = (!held && to) || days.at(-1) || today;
  const figures = invoiceFigures(ctx, config, rows);
  // A selection names its client when all its entries share one.
  const owners = new Set(rows.map((row) => row.client?.id ?? null));
  const only = rows[0]?.client;
  const client =
    scope.client ??
    (owners.size === 1 && only
      ? { id: only.id, name: only.name, address: only.address }
      : null);
  const missing = [
    ...(!client || client.address?.trim() ? [] : ["address"]),
    ...new Set(
      figures.lines
        .filter((line) => line.rateCents === null)
        .map((line) => `rate:${line.project?.slug ?? "ohne-projekt"}`),
    ),
  ];
  const task = held?.claim
    ? await ctx.db.query.task.findFirst({
        where: (t, { eq }) => eq(t.id, held.claim as string),
      })
    : undefined;
  return {
    client,
    rows,
    figures,
    revision: invoiceRevision(rows, figures, config.currency),
    from: fromDay,
    to: toDay,
    missing,
    boundary,
    remaining,
    claim: held?.claim
      ? {
          id: held.claim,
          task: task
            ? { num: task.num, title: task.title, status: task.status }
            : null,
        }
      : null,
  };
}

const range = (from: string, to: string, language: Language) =>
  `${shortDate(from, language)} – ${shortDate(to, language)}`;

/**
 * The invoice task's title, written by the server for whoever hands off. It
 * fits an agent's 120-character title, so an owner's agent can hand off a
 * client with a long name too: the period goes first, then the name is
 * shortened with a visible ellipsis. The body keeps the full name and period.
 */
function invoiceTitle(name: string, period: string, language: Language) {
  const fits = (text: string) => Array.from(text).length <= 120;
  const full = t(language, "serverErrors.invoiceTitleWithClient", {
    client: name,
    period,
  });
  if (fits(full)) return full;
  const withoutPeriod = t(language, "serverErrors.invoiceTitleClientOnly", {
    client: name,
  });
  if (fits(withoutPeriod)) return withoutPeriod;
  const prefixLen = Array.from(
    t(language, "serverErrors.invoiceTitleClientOnly", { client: "" }),
  ).length;
  const maxName = Math.max(10, 119 - prefixLen);
  return t(language, "serverErrors.invoiceTitleClientOnly", {
    client: `${Array.from(name).slice(0, maxName).join("").trimEnd()}…`,
  });
}

/**
 * The read half of invoicing: what an invoice for one client (or for a
 * selection of entries) needs, in one call, so any agent can write it in any
 * tool and then mark the entries with `time.invoice`. The figures and the
 * revision come from here only; a client shows them and sends the revision
 * back with the hand-off or the marking.
 */
const draft = defineOp({
  name: "time.invoice_draft",
  mcp: "code-only",
  kind: "read",
  summary:
    "Gather everything an invoice for one client or a selection of entries needs: billing address, period, positions by project with hours, rate and amount as an invoice computes them, totals, the entries it bills, its revision, the proof-of-work export and what to call afterwards.",
  positional: ["client"],
  input: z.strictObject({
    client: clientRef.optional(),
    ids: z
      .array(recordId)
      .min(1)
      .max(most)
      .optional()
      .describe(
        "Exactly these entries instead of a client's open time, e.g. a selection to mark as invoiced.",
      ),
    from: date
      .optional()
      .describe("First day (default: the oldest open entry's day)."),
    to: date.optional().describe("Last day (default: today)."),
  }),
  async handler(ctx, { client: ref, ids, from, to }) {
    await timeOwner(ctx);
    if (ids ? ref || from || to : !ref)
      validation("Pass a client with an optional range, or entry IDs.");
    const config = await settings(ctx);
    const set = await invoiceSet(
      ctx,
      config,
      ids ? { ids } : { client: await getClient(ctx, ref as string), from, to },
    );
    const { client } = set;
    const entryIds = set.rows.map((row) => row.entry.id);
    const { lines, totals } = set.figures;
    return {
      client: client
        ? { id: client.id, name: client.name, address: client.address ?? null }
        : null,
      sender: {
        name: config.companyName ?? null,
        address: config.companyAddress ?? null,
      },
      from: set.from,
      to: set.to,
      currency: config.currency,
      positions: lines.map((line) => ({
        project: line.project,
        rateCents: line.rateCents,
        hours: line.hours,
        seconds: line.seconds,
        roundedSeconds: line.billedSeconds,
        amountCents: line.amountCents,
        entries: line.shares.length,
      })),
      totals: {
        hours: totals.hours,
        roundedSeconds: totals.billedSeconds,
        amountCents: totals.amountCents,
      },
      entryIds,
      /** Names this set and its figures; the hand-off and time.invoice need it. */
      revision: set.revision,
      /** Open entries beyond this invoice's limit; they go on the next one. */
      remaining: set.remaining,
      /** Entries the given range cuts through: split them or widen the range. */
      boundary: set.boundary,
      missing: set.missing,
      /** The hand-off that holds these entries, if any. */
      claim: set.claim,
      export: {
        op: "time.export" as const,
        input: {
          kind: "leistungsnachweis" as const,
          format: "pdf" as const,
          ids: entryIds,
        },
      },
      afterwards: {
        op: "time.invoice" as const,
        input: set.claim
          ? {
              ref: "<Rechnungsnummer>",
              claim: set.claim.task ? `Z-${set.claim.task.num}` : set.claim.id,
              revision: set.revision,
            }
          : {
              ref: "<Rechnungsnummer>",
              ids: entryIds,
              // A client's invoice needs every rate; a selection may bill 0.
              ...(ids ? {} : { amountCents: totals.amountCents }),
              revision: set.revision,
            },
      },
      title: await (async () => {
        const language = await resolvedWorkspaceLanguage(ctx.db);
        const span = range(set.from, set.to, language);
        return client
          ? t(language, "serverErrors.invoiceTitleWithClient", {
              client: client.name,
              period: span,
            })
          : t(language, "serverErrors.invoiceTitleNoClient", { period: span });
      })(),
    };
  },
});

/**
 * The hand-off: an agent of an owner writes the invoice. The entries are held
 * for it at the figures of the draft, so the invoice, its attachment and the
 * final marking cannot drift apart, and a second hand-off finds the first.
 */
const handoff = defineOp({
  name: "time.invoice_handoff",
  mcp: "code-only",
  kind: "write",
  summary:
    "Hand one client's open time to an owner's agent as an invoice task. Holds the entries at their draft figures until time.invoice or time.uninvoice; a repeat returns the same task.",
  positional: ["client", "agent"],
  input: z.strictObject({
    client: clientRef,
    agent: actorRef.describe("Handle of an agent that works for an owner."),
    revision: z
      .string()
      .max(64)
      .describe(
        "The revision from time.invoice_draft for this client. If the open time changed since, the call fails: read the draft again.",
      ),
  }),
  async handler(ctx, { client: ref, agent: handle, revision: seen }) {
    await timeOwner(ctx);
    const agent = await getActor(ctx, handle);
    const principal = agent.ownerId
      ? await entryActor(ctx, agent.ownerId)
      : null;
    if (
      agent.kind !== "agent" ||
      principal?.role !== "owner" ||
      principal.kind !== "human" ||
      principal.disabledAt
    )
      forbidden(
        "Hand invoices to an agent of a workspace owner; the figures are for owners.",
      );
    const config = await settings(ctx);
    const client = await getClient(ctx, ref);
    const set = await invoiceSet(ctx, config, { client });
    if (set.claim)
      return { claim: set.claim.task, reused: true, entries: set.rows.length };
    if (!set.rows.length)
      conflict(`Everything for ${client.name} is invoiced already.`);
    // Under the write lock: only the time the owner looked at is handed off.
    if (set.revision !== seen)
      conflict(
        `The open time for ${client.name} changed after you looked at the draft. Look at the draft again before handing it off.`,
      );
    if (set.missing.length)
      validation(
        `Add ${set.missing.map((item) => (item === "address" ? "the billing address" : `the hourly rate of ${item.slice(5)}`)).join(" and ")} before handing off the invoice.`,
      );
    const ids = set.rows.map((row) => row.entry.id).sort();
    // A second hand-off at the same moment waits here and then finds these
    // entries held, instead of writing a second invoice task.
    const locked = await ctx.db
      .select()
      .from(s.timeEntry)
      .where(inArray(s.timeEntry.id, ids))
      .orderBy(s.timeEntry.id)
      .for("update");
    if (
      locked.length !== ids.length ||
      locked.some((entry) => entry.invoiceClaim || entry.invoicedAt)
    )
      conflict("These entries were just handed off or invoiced. Look again.");
    const language = await resolvedWorkspaceLanguage(ctx.db);
    const span = range(set.from, set.to, language);
    const project = set.figures.lines.find((line) => line.project)?.project;
    const task = await createTask(ctx, {
      title: invoiceTitle(client.name, span, language),
      body: [
        t(language, "serverErrors.invoiceBodyIntro", {
          client: client.name,
          period: span,
          count: ids.length,
        }),
        t(language, "serverErrors.invoiceBodyDraft", {
          clientJson: JSON.stringify(client.name),
        }),
        t(language, "serverErrors.invoiceBodyAfter"),
      ].join("\n\n"),
      assignee: agent.handle,
      project: project?.slug,
      confirmed: true,
    });
    for (const row of set.rows) {
      const share = set.figures.byEntry.get(row.entry.id);
      await ctx.audit.update("time_entry", row.entry, {
        invoiceClaim: task.id,
        invoiceBilledSeconds: share?.billedSeconds ?? 0,
        invoiceAmountCents: share?.amountCents ?? 0,
        invoiceRoundingMinutes:
          row.client?.roundingMinutes ?? config.roundingMinutes,
        invoiceRoundingMode: config.roundingMode,
      });
    }
    return {
      claim: { num: task.num, title: task.title, status: task.status },
      reused: false,
      entries: ids.length,
    };
  },
});

export const invoiceOps = [draft, handoff] as const;
