import { eq, gt, isNotNull, isNull, or, sql } from "drizzle-orm";
import { z } from "zod";
import * as s from "../db/schema.ts";
import { conflict, found } from "../errors.ts";
import { defineOp, type OpContext } from "../ops/define.ts";
import { date, recordId, stamp } from "../ops/fields.ts";
import { fieldLimits } from "../text-limits.ts";
import {
  type Client,
  isTimeOwner,
  type Settings,
  settings,
  timeOwner,
} from "./access.ts";
import { timezone } from "./calendar.ts";
import { germanState } from "./holidays.ts";

export const cents = z.number().int().min(0).max(2147483647);
export const capacity = z.number().int().min(0).max(1440);
const roundingMinutes = z.union([z.literal(0), z.literal(6), z.literal(15)]);
const weekday = z.number().int().min(1).max(7);
const note = z.string().max(2000).nullable().optional();
export const clientRef = z
  .string()
  .trim()
  .min(1)
  .max(120)
  .describe("Client name or UUID.");

export async function getClient(ctx: OpContext, ref: string) {
  const [row] = await ctx.db
    .select()
    .from(s.client)
    .where(
      or(
        recordId.safeParse(ref).success ? eq(s.client.id, ref) : undefined,
        sql`lower(${s.client.name}) = lower(${ref})`,
      ),
    )
    .limit(1);
  return found(row, "Client");
}
function publicClient(client: Client, owner: boolean) {
  const { roundingMinutes, ...profile } = client;
  return { ...profile, ...(owner ? { roundingMinutes } : {}) };
}
const clientFields = {
  name: z
    .string()
    .trim()
    .min(1)
    .max(fieldLimits.clientName)
    .describe("Client name."),
  note: note.describe("Client note."),
  address: note.describe("Billing address."),
  roundingMinutes: roundingMinutes
    .nullable()
    .optional()
    .describe("Billing step in minutes, or null for workspace default."),
};
const clientList = defineOp({
  name: "client.list",
  mcp: "code-only",
  kind: "read",
  summary: "List workspace clients.",
  input: z.strictObject({
    archived: z.boolean().optional().describe("Include archived clients."),
  }),
  async handler(ctx, { archived }) {
    const owner = await isTimeOwner(ctx);
    const clients = await ctx.db
      .select()
      .from(s.client)
      .where(archived ? undefined : isNull(s.client.archivedAt))
      .orderBy(s.client.name);
    return clients.map((client) => publicClient(client, owner));
  },
});
const clientCreate = defineOp({
  name: "client.create",
  mcp: "code-only",
  kind: "write",
  summary: "Create a client.",
  positional: ["name"],
  input: z.strictObject(clientFields),
  async handler(ctx, input) {
    await timeOwner(ctx);
    return ctx.audit.insert("client", input);
  },
});
const clientUpdate = defineOp({
  name: "client.update",
  mcp: "code-only",
  kind: "write",
  summary: "Change a client's billing details.",
  positional: ["client"],
  input: z.strictObject({
    ...clientFields,
    name: clientFields.name.optional(),
    client: clientRef,
  }),
  async handler(ctx, { client, ...values }) {
    await timeOwner(ctx);
    const row = await getClient(ctx, client);
    return Object.keys(values).length
      ? ctx.audit.update("client", row, values)
      : row;
  },
});
const clientArchive = defineOp({
  name: "client.archive",
  mcp: "code-only",
  kind: "destructive",
  summary: "Archive or restore a client.",
  positional: ["client"],
  input: z.strictObject({
    client: clientRef,
    archived: z.boolean().optional().describe("Set false to restore."),
  }),
  async handler(ctx, { client, archived = true }) {
    await timeOwner(ctx);
    const row = await getClient(ctx, client);
    if (Boolean(row.archivedAt) === archived) return row;
    return ctx.audit.update("client", row, {
      archivedAt: archived ? stamp(ctx) : null,
    });
  },
});
const settingsRead = defineOp({
  name: "time.settings",
  kind: "read",
  summary: "Read workspace time settings.",
  input: z.strictObject({}),
  async handler(ctx) {
    const { defaultRateCents, ...config } = await settings(ctx);
    return {
      ...config,
      timezone: timezone(ctx),
      ...((await isTimeOwner(ctx)) ? { defaultRateCents } : {}),
    };
  },
});
export async function assertCurrencyChangeSafe(
  ctx: OpContext,
  currency: string,
) {
  const config = await settings(ctx);
  if (config.currency === currency) return;
  const entry = await ctx.db.query.timeEntry.findFirst({
    where: or(
      gt(s.timeEntry.rateCents, 0),
      gt(s.timeEntry.costRateCents, 0),
      isNotNull(s.timeEntry.invoicedAt),
    ),
    columns: { id: true },
  });
  if (entry)
    conflict(
      "The workspace currency cannot change while time has a frozen rate or invoice.",
    );
}
const settingsUpdate = defineOp({
  name: "time.settings_update",
  mcp: "code-only",
  kind: "write",
  summary: "Change workspace time settings.",
  input: z.strictObject({
    currency: z
      .string()
      .regex(/^[A-Z]{3}$/)
      .optional()
      .describe("Three-letter billing currency."),
    defaultRateCents: cents
      .nullable()
      .optional()
      .describe("Fallback hourly billing rate in cents."),
    roundingMinutes: roundingMinutes
      .optional()
      .describe("Billing step in minutes."),
    roundingMode: z
      .enum(s.roundingMode.enumValues)
      .optional()
      .describe("Round up or to the nearest step."),
    dailyCapacityMinutes: capacity
      .optional()
      .describe("Default person capacity in minutes per workday."),
    workdays: z
      .array(weekday)
      .max(7)
      .optional()
      .describe("Workdays, ISO weekday numbers 1 through 7."),
    weekStart: weekday
      .optional()
      .describe("Preferred calendar start, ISO weekday number."),
    requireProject: z
      .boolean()
      .optional()
      .describe(
        "Require a project on every entry of a week before it can be submitted. Never blocks starting a timer.",
      ),
    requireDescription: z
      .boolean()
      .optional()
      .describe("Require a description for finished time."),
    lockedUntil: date
      .nullable()
      .optional()
      .describe("Freeze time through this local date."),
    companyName: note.describe("Company name for invoice attachments."),
    companyAddress: note.describe(
      "Company billing address for invoice attachments.",
    ),
    holidayState: germanState
      .optional()
      .describe("Default German federal state for public holidays."),
  }),
  async handler(ctx, input): Promise<Settings> {
    await timeOwner(ctx);
    if (input.currency) await assertCurrencyChangeSafe(ctx, input.currency);
    if (input.workdays) input.workdays = [...new Set(input.workdays)].sort();
    const row = await settings(ctx);
    return Object.keys(input).length
      ? ctx.audit.update("time_settings", row, input)
      : row;
  },
});
export const masterOps = [
  clientList,
  clientCreate,
  clientUpdate,
  clientArchive,
  settingsRead,
  settingsUpdate,
] as const;
