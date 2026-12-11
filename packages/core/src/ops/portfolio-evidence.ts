import { and, desc, eq, gte, isNull, lte, or } from "drizzle-orm";
import { alias } from "drizzle-orm/pg-core";
import { z } from "zod";
import { isAreaOn, readAreas } from "../areas.ts";
import { requireRecordChange, visibleReference } from "../db/record-areas.ts";
import * as s from "../db/schema.ts";
import { found, validation } from "../errors.ts";
import { fieldLimits } from "../text-limits.ts";
import { defineOp, type OpContext, type RunContext } from "./define.ts";
import { Deletion, dryRun } from "./deletion.ts";
import { date, recordId, searchLike, stamp, today } from "./fields.ts";
import {
  agentWritten,
  authorship,
  changedText,
  getAsset,
  line,
  portfolioRef,
  protectPortfolioText,
  requireProtectedRemoval,
  validateRef,
} from "./portfolio-fields.ts";

const link = defineOp({
  name: "link.add",
  summary: "Connect two assets, projects or ideas.",
  kind: "write",
  positional: ["from", "to", "label"],
  input: z.strictObject({
    from: portfolioRef,
    to: portfolioRef,
    label: line(fieldLimits.linkLabel, "Relationship label."),
    note: z
      .string()
      .max(fieldLimits.linkNote)
      .optional()
      .describe("Optional context for this connection."),
  }),
  async handler(ctx, input) {
    if (input.from === input.to) validation("Choose two distinct endpoints.");
    await validateRef(ctx, input.from);
    await validateRef(ctx, input.to);
    return ctx.audit.insert("portfolio_link", {
      ...input,
      createdBy: ctx.actor.id,
      agentWritten: agentWritten(ctx),
    });
  },
});
const linkRemove = defineOp({
  name: "link.remove",
  summary: "Remove a portfolio connection.",
  kind: "destructive",
  positional: ["id"],
  input: z.strictObject({ id: recordId, dryRun }),
  async handler(ctx, { id, dryRun }) {
    const [row] = await ctx.db
      .select()
      .from(s.portfolioLink)
      .where(eq(s.portfolioLink.id, id));
    const entry = found(row, "Link");
    await requireRecordChange(
      ctx.db,
      () => readAreas(ctx.db),
      "portfolio_link",
      entry,
      entry,
    );
    requireProtectedRemoval(ctx, { textBy: entry.createdBy });
    const plan = new Deletion(ctx, id, dryRun);
    plan.remove("portfolio_link", [entry]);
    return plan.finish("Removed portfolio connection.");
  },
});
function linksOf(of?: string) {
  return of
    ? or(eq(s.portfolioLink.from, of), eq(s.portfolioLink.to, of))
    : undefined;
}

export async function listLinks(ctx: OpContext, of?: string) {
  const ideas = await isAreaOn(ctx.db, "ideas");
  return ctx.db
    .select()
    .from(s.portfolioLink)
    .where(
      and(
        linksOf(of),
        ideas
          ? undefined
          : and(
              visibleReference(s.portfolioLink.from),
              visibleReference(s.portfolioLink.to),
            ),
      ),
    )
    .orderBy(desc(s.portfolioLink.createdAt), s.portfolioLink.id);
}
export async function renamePortfolioProject(
  ctx: RunContext,
  fromSlug: string,
  toSlug: string,
) {
  const from = `project:${fromSlug}`;
  const to = `project:${toSlug}`;
  const links = await ctx.db
    .select()
    .from(s.portfolioLink)
    .where(linksOf(from));
  for (const link of links)
    await ctx.audit.update("portfolio_link", link, {
      from: link.from === from ? to : link.from,
      to: link.to === from ? to : link.to,
    });
  const wins = await ctx.db.select().from(s.win).where(eq(s.win.of, from));
  for (const win of wins) await ctx.audit.update("win", win, { of: to });
}
const linkList = defineOp({
  name: "link.list",
  summary: "List portfolio connections.",
  kind: "read",
  input: z.strictObject({ of: portfolioRef.optional() }),
  async handler(ctx, { of }) {
    return listLinks(ctx, of);
  },
});

const winFields = {
  sentence: line(fieldLimits.winSentence, "One concrete proof point."),
  kind: z.enum(s.winKind.enumValues).describe("Kind of proof."),
  at: date.optional(),
  contactId: recordId
    .nullable()
    .optional()
    .describe("Contact who said or did it."),
  of: portfolioRef
    .nullable()
    .optional()
    .describe("Asset, project or idea it belongs to."),
  pinned: z.boolean().optional().describe("Pin to the overview."),
};
async function checkWin(
  ctx: OpContext,
  input: { contactId?: string | null; of?: string | null },
) {
  if (
    input.contactId &&
    (await getAsset(ctx, input.contactId)).kind !== "kontakt"
  )
    validation("Choose a contact.");
  if (input.of) await validateRef(ctx, input.of);
}
const winAddInput = z.strictObject({
  ...winFields,
  kind: winFields.kind.default("meilenstein"),
});
export async function addWin(
  ctx: RunContext,
  input: z.output<typeof winAddInput>,
  proof?: Pick<typeof s.win.$inferInsert, "sourceId" | "evidence">,
) {
  await checkWin(ctx, input);
  return ctx.audit.insert("win", {
    ...input,
    ...proof,
    at: input.at ?? today(ctx),
    ...authorship(ctx),
  });
}
const winAdd = defineOp({
  name: "win.add",
  summary: "Record a concrete proof point.",
  kind: "write",
  positional: ["sentence"],
  input: winAddInput,
  handler: addWin,
});
export const approveWin = (
  ctx: RunContext,
  suggestion: typeof s.portfolioSuggestion.$inferSelect,
) =>
  addWin({ ...ctx, proposed: true }, winAddInput.parse(suggestion.input), {
    sourceId: suggestion.sourceId,
    evidence: suggestion.evidence,
  });
export async function getWin(ctx: OpContext, id: string) {
  const [row] = await ctx.db
    .select()
    .from(s.win)
    .where(and(eq(s.win.id, id), isNull(s.win.removedAt)));
  return found(row, "Win");
}
export const winUpdate = defineOp({
  name: "win.update",
  summary: "Edit or pin a proof point.",
  kind: "write",
  positional: ["id"],
  input: z.strictObject(winFields).partial().extend({ id: recordId }),
  async handler(ctx, { id, ...input }) {
    const row = await getWin(ctx, id);
    await requireRecordChange(ctx.db, () => readAreas(ctx.db), "win", row, row);
    if (!changedText(row, input, Object.keys(input)).length) return row;
    await checkWin(ctx, {
      contactId:
        input.contactId === row.contactId ? undefined : input.contactId,
      of: input.of === row.of ? undefined : input.of,
    });
    const fields = ["sentence", "kind", "at", "contactId", "of"];
    const suggestion = await protectPortfolioText(
      ctx,
      "win.update",
      row,
      { id, ...input },
      row.sentence,
      fields,
    );
    if (suggestion) return suggestion;
    const authors = changedText(row, input, fields).length
      ? { textBy: ctx.actor.id, agentWritten: agentWritten(ctx) }
      : {};
    return ctx.audit.update("win", row, { ...input, ...authors });
  },
});
const winRemove = defineOp({
  name: "win.remove",
  summary: "Remove a proof point.",
  kind: "destructive",
  positional: ["id"],
  input: z.strictObject({ id: recordId, dryRun }),
  async handler(ctx, { id, dryRun }) {
    const row = await getWin(ctx, id);
    await requireRecordChange(ctx.db, () => readAreas(ctx.db), "win", row, row);
    requireProtectedRemoval(ctx, row);
    const plan = new Deletion(ctx, id, dryRun);
    let result = row;
    plan.add("deleted", "win", [row.sentence], async () => {
      result = await ctx.audit.update("win", row, { removedAt: stamp(ctx) });
    });
    const preview = await plan.finish("Removed proof point.");
    return { ...result, ...preview };
  },
});
const filters = z.strictObject({
  of: portfolioRef.optional(),
  kind: winFields.kind.optional(),
  from: date.optional().describe("First date, inclusive."),
  to: date.optional().describe("Last date, inclusive."),
  pinned: winFields.pinned,
});
const contact = alias(s.asset, "win_contact");
export async function listWins(
  ctx: OpContext,
  filter: z.output<typeof filters> & {
    query?: string;
    max?: number;
    contactId?: string;
  } = {},
) {
  const { of, kind, from, to, pinned, query, max, contactId } = filter;
  const ideas = await isAreaOn(ctx.db, "ideas");
  const queryRows = ctx.db
    .select({
      id: s.win.id,
      sentence: s.win.sentence,
      kind: s.win.kind,
      at: s.win.at,
      contactId: s.win.contactId,
      contact: contact.title,
      of: s.win.of,
      pinned: s.win.pinned,
      agentWritten: s.win.agentWritten,
      evidence: s.win.evidence,
      sourceId: s.win.sourceId,
    })
    .from(s.win)
    .leftJoin(contact, eq(s.win.contactId, contact.id))
    .where(
      and(
        isNull(s.win.removedAt),
        ideas ? undefined : visibleReference(s.win.of),
        of && contactId
          ? or(eq(s.win.of, of), eq(s.win.contactId, contactId))
          : of
            ? eq(s.win.of, of)
            : undefined,
        kind ? eq(s.win.kind, kind) : undefined,
        from ? gte(s.win.at, from) : undefined,
        to ? lte(s.win.at, to) : undefined,
        pinned === undefined ? undefined : eq(s.win.pinned, pinned),
        query
          ? or(
              searchLike(s.win.sentence, query),
              searchLike(contact.title, query),
            )
          : undefined,
      ),
    )
    .orderBy(desc(s.win.at), desc(s.win.createdAt), s.win.id);
  return max === undefined ? queryRows : queryRows.limit(max);
}
const winList = defineOp({
  name: "win.list",
  summary: "List proof points, newest first.",
  kind: "read",
  input: filters,
  async handler(ctx, input) {
    return listWins(ctx, input);
  },
});
export const portfolioEvidenceOps = [
  link,
  linkRemove,
  linkList,
  winAdd,
  winUpdate,
  winRemove,
  winList,
] as const;
