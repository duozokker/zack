import {
  and,
  arrayContains,
  desc,
  eq,
  inArray,
  isNull,
  notInArray,
  or,
} from "drizzle-orm";
import { z } from "zod";
import * as s from "../db/schema.ts";
import { conflict, validation } from "../errors.ts";
import { fieldLimits } from "../text-limits.ts";
import { defineOp, type OpContext } from "./define.ts";
import {
  date,
  getProject,
  projectRef,
  recordId,
  searchLike,
  stamp,
  today,
} from "./fields.ts";
import { listLinks, listWins } from "./portfolio-evidence.ts";
import {
  agentWritten,
  authorship,
  changedText,
  getAsset,
  ideaNodes,
  line,
  portfolioRef,
  protectPortfolioText,
  requireProtectedRemoval,
} from "./portfolio-fields.ts";
import { listRoutines } from "./routines.ts";

const kind = z.enum(s.assetKind.enumValues).describe("Portfolio category.");
const status = z
  .enum([...s.assetStates.produkt, ...s.assetStates.hebel])
  .describe("Products use aktiv to eingestellt; levers use idee to beendet.");
const rating = z.number().int().min(1).max(5);
const ratings = {
  value: rating.optional().describe("Value score from 1 to 5."),
  effort: rating.optional().describe("Effort from 1 to 5."),
  confidence: rating.optional().describe("Confidence from 1 to 5."),
};
const details = {
  title: line(fieldLimits.assetTitle, "Asset name."),
  summary: line(fieldLimits.assetSummary, "One-line summary.")
    .or(z.literal(""))
    .optional()
    .describe("One-line summary; an empty string clears it."),
  notes: z
    .string()
    .max(fieldLimits.assetNotes)
    .optional()
    .describe("Markdown notes."),
  tags: z.array(line(40, "Tag.")).max(20).optional(),
  status: status.optional(),
  project: projectRef
    .nullable()
    .optional()
    .describe("A product's project slug; null unlinks it."),
  relationship: z
    .string()
    .max(fieldLimits.assetLine)
    .nullable()
    .optional()
    .describe("How you know this contact."),
  useFor: z
    .string()
    .max(fieldLimits.assetLine)
    .nullable()
    .optional()
    .describe("What this contact can help with."),
  lastContact: date
    .nullable()
    .optional()
    .describe("Date you were last in touch."),
  expectedEffect: z
    .string()
    .max(fieldLimits.assetLine)
    .nullable()
    .optional()
    .describe("Expected impact of this lever."),
  ...ratings,
};
const editableText = [
  "title",
  "summary",
  "notes",
  "tags",
  "relationship",
  "useFor",
  "expectedEffect",
];
async function checkDetails(
  ctx: OpContext,
  kind: (typeof s.assetKind.enumValues)[number],
  input: Partial<z.output<typeof assetDetails>>,
) {
  if (
    input.status &&
    !(s.assetStates[kind] as readonly string[]).includes(input.status)
  )
    validation("Choose a state for this asset kind.");
  if (
    kind !== "kontakt" &&
    [input.relationship, input.useFor, input.lastContact].some(
      (value) => value != null,
    )
  )
    validation("Relationship fields belong to contacts.");
  if (kind !== "hebel" && input.expectedEffect != null)
    validation("Expected effect belongs to levers.");
  if (kind !== "produkt" && input.project != null)
    validation(
      "Only products can have a linked project. Use a connection instead.",
    );
  if (input.project === undefined) return undefined;
  if (input.project === null) return null;
  const project = await getProject(ctx, input.project);
  if (project.archivedAt) conflict("Choose an active project.");
  return project.id;
}
const assetDetails = z.strictObject(details);
const create = defineOp({
  name: "asset.create",
  summary: "Add a product, contact or lever.",
  kind: "write",
  positional: ["kind", "title"],
  input: assetDetails.extend({ kind }),
  async handler(ctx, { kind, project, ...input }) {
    const projectId = await checkDetails(ctx, kind, { ...input, project });
    return ctx.audit.insert("asset", {
      ...input,
      kind,
      projectId,
      status: input.status ?? s.assetStates[kind][0] ?? null,
      ...authorship(ctx),
    });
  },
});
export const assetUpdate = defineOp({
  name: "asset.update",
  summary: "Edit an asset. Agent edits to protected text become suggestions.",
  kind: "write",
  positional: ["id"],
  input: assetDetails.partial().extend({ id: recordId }),
  async handler(ctx, { id, project, ...input }) {
    const row = await getAsset(ctx, id);
    const projectId = await checkDetails(ctx, row.kind, { ...input, project });
    const patch = { ...input, projectId };
    if (!changedText(row, patch, Object.keys(patch)).length) return row;
    const suggestion = await protectPortfolioText(
      ctx,
      "asset.update",
      row,
      { id, project, ...input },
      row.title,
      editableText,
      patch,
    );
    if (suggestion) return suggestion;
    const authors = changedText(row, input, editableText).length
      ? { textBy: ctx.actor.id, agentWritten: agentWritten(ctx) }
      : {};
    return ctx.audit.update("asset", row, { ...input, ...authors, projectId });
  },
});
const archive = defineOp({
  name: "asset.archive",
  summary: "Archive an asset and keep its evidence.",
  kind: "destructive",
  positional: ["id"],
  input: z.strictObject({ id: recordId }),
  async handler(ctx, { id }) {
    const row = await getAsset(ctx, id);
    requireProtectedRemoval(ctx, row);
    return ctx.audit.update("asset", row, { archivedAt: stamp(ctx) });
  },
});
const rate = defineOp({
  name: "asset.rate",
  summary: "Set value, effort or confidence.",
  kind: "write",
  positional: ["id"],
  input: z.strictObject({ id: recordId, ...ratings }),
  async handler(ctx, { id, ...input }) {
    const row = await getAsset(ctx, id);
    return Object.values(input).some((value) => value !== undefined)
      ? ctx.audit.update("asset", row, input)
      : row;
  },
});
const metric = defineOp({
  name: "asset.metric",
  summary: "Record a dated product number.",
  kind: "write",
  positional: ["id", "label", "value"],
  input: z.strictObject({
    id: recordId,
    label: line(fieldLimits.metricLabel, "Metric name."),
    value: z.number().describe("For metric, the measured number."),
    at: date.optional(),
  }),
  async handler(ctx, { id, label, value, at }) {
    if ((await getAsset(ctx, id)).kind !== "produkt")
      validation("Only products have metrics.");
    return ctx.audit.insert("asset_metric", {
      assetId: id,
      label,
      value,
      at: at ?? today(ctx),
      createdBy: ctx.actor.id,
      agentWritten: agentWritten(ctx),
    });
  },
});

const filters = z.strictObject({
  kind: kind.optional(),
  status: status.optional(),
  tag: line(40, "Exact tag.").optional(),
  query: line(fieldLimits.assetQuery, "Search portfolio text.").optional(),
  project: projectRef.optional(),
});
function listAssets(
  ctx: OpContext,
  { kind, status, tag, query, project }: z.output<typeof filters> = {},
  max?: number,
) {
  const rows = ctx.db
    .select({
      id: s.asset.id,
      title: s.asset.title,
      kind: s.asset.kind,
      status: s.asset.status,
      summary: s.asset.summary,
      tags: s.asset.tags,
      value: s.asset.value,
      effort: s.asset.effort,
      confidence: s.asset.confidence,
      project: s.project.slug,
      agentWritten: s.asset.agentWritten,
      useFor: s.asset.useFor,
      lastContact: s.asset.lastContact,
      expectedEffect: s.asset.expectedEffect,
    })
    .from(s.asset)
    .leftJoin(s.project, eq(s.asset.projectId, s.project.id))
    .where(
      and(
        isNull(s.asset.archivedAt),
        kind ? eq(s.asset.kind, kind) : undefined,
        status ? eq(s.asset.status, status) : undefined,
        tag ? arrayContains(s.asset.tags, [tag]) : undefined,
        project ? eq(s.project.slug, project) : undefined,
        query
          ? or(
              searchLike(s.asset.title, query),
              searchLike(s.asset.summary, query),
              searchLike(s.asset.notes, query),
              searchLike(s.asset.useFor, query),
              searchLike(s.asset.relationship, query),
              searchLike(s.asset.expectedEffect, query),
            )
          : undefined,
      ),
    )
    .orderBy(s.asset.title, s.asset.id);
  return max === undefined ? rows : rows.limit(max);
}
const list = defineOp({
  name: "asset.list",
  summary: "Find products, contacts and levers.",
  kind: "read",
  input: filters,
  async handler(ctx, input) {
    return listAssets(ctx, input);
  },
});
function metrics(ctx: OpContext, ids: string[]) {
  return ctx.db
    .select()
    .from(s.assetMetric)
    .where(inArray(s.assetMetric.assetId, ids))
    .orderBy(
      desc(s.assetMetric.at),
      desc(s.assetMetric.createdAt),
      s.assetMetric.id,
    );
}
const get = defineOp({
  name: "asset.get",
  summary: "Read an asset, its evidence and its connections.",
  kind: "read",
  positional: ["id"],
  input: z.strictObject({ id: recordId }),
  async handler(ctx, { id }) {
    const asset = await getAsset(ctx, id, true);
    const of = `asset:${id}`;
    const [links, wins, numbers, openTasks, project, routines] =
      await Promise.all([
        listLinks(ctx, of),
        listWins(ctx, {
          of,
          contactId: asset.kind === "kontakt" ? id : undefined,
        }),
        metrics(ctx, [id]),
        asset.projectId
          ? ctx.db
              .select({
                num: s.task.num,
                title: s.task.title,
                status: s.task.status,
              })
              .from(s.task)
              .where(
                and(
                  eq(s.task.projectId, asset.projectId),
                  notInArray(s.task.status, ["done", "trash", "draft"]),
                ),
              )
              .orderBy(s.task.num)
          : [],
        asset.projectId
          ? ctx.db
              .select({ slug: s.project.slug, name: s.project.name })
              .from(s.project)
              .where(eq(s.project.id, asset.projectId))
          : [],
        listRoutines(ctx, id),
      ]);
    return {
      ...asset,
      links,
      wins,
      metrics: numbers,
      openTasks,
      routines,
      project: project[0] ?? null,
    };
  },
});

const map = defineOp({
  name: "asset.map",
  summary: "Read the portfolio network or a node and its neighbours.",
  kind: "read",
  input: z.strictObject({ focus: portfolioRef.optional() }),
  async handler(ctx, { focus }) {
    const [assets, projects, ideas, links] = await Promise.all([
      listAssets(ctx),
      ctx.db
        .select({ slug: s.project.slug, title: s.project.name })
        .from(s.project)
        .where(isNull(s.project.archivedAt))
        .orderBy(s.project.name, s.project.id),
      ideaNodes(ctx.db),
      listLinks(ctx),
    ]);
    const nodes = [
      ...assets.map(
        ({ id, kind, title, status, value, effort, confidence }) => ({
          id: `asset:${id}`,
          kind,
          title,
          status,
          value,
          effort,
          confidence,
        }),
      ),
      ...projects.map(({ slug, title }) => ({
        id: `project:${slug}`,
        kind: "project" as const,
        title,
        status: null,
        value: null,
        effort: null,
        confidence: null,
      })),
      ...ideas.map((idea) => ({
        ...idea,
        value: null,
        effort: null,
        confidence: null,
      })),
    ];
    const ids = new Set(nodes.map(({ id }) => id));
    const edges = links.filter(({ from, to }) => ids.has(from) && ids.has(to));
    if (!focus) return { nodes, edges };
    const connected = edges.filter(
      ({ from, to }) => from === focus || to === focus,
    );
    const neighbours = new Set([
      focus,
      ...connected.flatMap(({ from, to }) => [from, to]),
    ]);
    return {
      nodes: nodes.filter(({ id }) => neighbours.has(id)),
      edges: connected,
    };
  },
});
const overview = defineOp({
  name: "asset.overview",
  summary: "See products, strongest contacts and recent proof.",
  kind: "read",
  input: z.strictObject({}),
  async handler(ctx) {
    const [products, contacts, latestWins, pinnedWins, routines] =
      await Promise.all([
        listAssets(ctx, { kind: "produkt" }),
        listAssets(ctx, { kind: "kontakt" }),
        listWins(ctx, { max: 8 }),
        listWins(ctx, { pinned: true, max: 8 }),
        listRoutines(ctx, undefined, true),
      ]);
    const numbers = await metrics(
      ctx,
      products.map(({ id }) => id),
    );
    const productsWithNumbers = products.map((product) => {
      const latest =
        numbers.find(({ assetId }) => assetId === product.id) ?? null;
      const previous =
        latest &&
        numbers.find(
          ({ assetId, label, id }) =>
            assetId === product.id &&
            label === latest.label &&
            id !== latest.id,
        );
      return {
        ...product,
        latest,
        trend: latest && previous ? latest.value - previous.value : null,
      };
    });
    return {
      products: productsWithNumbers,
      latestWins,
      pinnedWins,
      routines,
      contacts: contacts
        .sort((a, b) => b.confidence - a.confidence || b.value - a.value)
        .slice(0, 6),
    };
  },
});
export async function searchPortfolio(
  ctx: OpContext,
  query: string,
  max: number,
) {
  const [assets, wins] = await Promise.all([
    listAssets(ctx, { query }, max),
    listWins(ctx, { query, max }),
  ]);
  return {
    assets: assets.map(({ id, kind, title }) => ({ id, kind, title })),
    wins: wins.map(({ id, sentence, kind }) => ({ id, title: sentence, kind })),
  };
}
export const assetOps = [
  create,
  assetUpdate,
  get,
  list,
  archive,
  metric,
  rate,
  map,
  overview,
] as const;
