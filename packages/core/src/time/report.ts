import { and, eq, gt, inArray, isNull, lt, or } from "drizzle-orm";
import { z } from "zod";
import { areaDisabled, isAreaOn } from "../areas.ts";
import * as s from "../db/schema.ts";
import { validation } from "../errors.ts";
import { defineOp, type RunContext } from "../ops/define.ts";
import { isTimeOwner, type Settings, settings } from "./access.ts";
import {
  dayAt,
  elapsed,
  iso,
  monday,
  segments,
  spanEnd,
  timezone,
} from "./calendar.ts";
import {
  calculations,
  type EntryRow,
  type Filters,
  filterFields,
  queryEntries,
} from "./entries.ts";
import { getClient } from "./master.ts";
import { period, periodFields } from "./workflow.ts";

const dimension = z.enum([
  "client",
  "project",
  "person",
  "task",
  "day",
  "week",
  "month",
  "tag",
  "billable",
  "description",
]);
type Dimension = z.infer<typeof dimension>;
export const groupBy = z
  .union([z.array(dimension).min(1).max(3), dimension])
  .transform((value) => (Array.isArray(value) ? value : [value]))
  .describe(
    "One report dimension or an array of up to three distinct dimensions.",
  );
export const rounding = z
  .boolean()
  .optional()
  .describe("Apply configured per-entry billing rounding (default true).");
export const reportFields = { ...periodFields, ...filterFields, rounding };
type Figures = ReturnType<typeof calculations> & { agentSeconds: number };
const empty = (): Figures => ({
  seconds: 0,
  billableSeconds: 0,
  roundedSeconds: 0,
  amountCents: 0,
  costCents: 0,
  agentSeconds: 0,
});
const figureKeys = Object.keys(empty()) as (keyof Figures)[];
type Label = { key: string | null; label: string };
type Bucket = {
  groupBy: Dimension | null;
  key: string | null;
  label: string;
  figures: Figures;
  entries: Set<string>;
  children: Map<string | null, Bucket>;
};
function bucket(groupBy: Dimension | null, { key, label }: Label): Bucket {
  return {
    groupBy,
    key,
    label,
    figures: empty(),
    entries: new Set(),
    children: new Map(),
  };
}
type PublicBucket = Omit<Bucket, "children" | "figures" | "entries"> &
  Omit<Figures, "amountCents" | "costCents" | "agentSeconds"> & {
    entryCount: number;
    amountCents?: number;
    costCents?: number;
    currency?: string;
    agentSeconds?: number;
    rows: PublicBucket[];
  };
function publicBucket(
  b: Bucket,
  currency: string | undefined,
  agent: boolean,
): PublicBucket {
  const { amountCents, costCents, agentSeconds, ...figures } = b.figures;
  return {
    groupBy: b.groupBy,
    key: b.key,
    label: b.label,
    ...figures,
    entryCount: b.entries.size,
    ...(currency === undefined ? {} : { amountCents, costCents, currency }),
    ...(agent ? { agentSeconds } : {}),
    rows: [...b.children.values()]
      .sort((a, b) => a.label.localeCompare(b.label, "de", { numeric: true }))
      .map((child) => publicBucket(child, currency, agent)),
  };
}
function add(
  b: Bucket,
  figures: Figures,
  id: string | undefined,
  depth: number,
  groups: Dimension[],
  labels: (dimension: Dimension) => Label[],
) {
  for (const key of figureKeys) b.figures[key] += figures[key];
  if (id) b.entries.add(id);
  const dimension = groups[depth];
  if (!dimension) return;
  const values = labels(dimension);
  for (const [index, label] of values.entries()) {
    const child = b.children.get(label.key) ?? bucket(dimension, label);
    b.children.set(label.key, child);
    const portion = empty();
    for (const key of figureKeys)
      portion[key] =
        Math.round((figures[key] * (index + 1)) / values.length) -
        Math.round((figures[key] * index) / values.length);
    add(child, portion, id, depth + 1, groups, labels);
  }
}
function calendarLabel(dimension: "day" | "week" | "month", day: string) {
  const key =
    dimension === "day"
      ? day
      : dimension === "week"
        ? monday(day)
        : day.slice(0, 7);
  return { key, label: key };
}
const missing = { key: null, label: "—" };
function labels(row: EntryRow, dim: Dimension, day: string): Label[] {
  switch (dim) {
    case "day":
    case "week":
    case "month":
      return [calendarLabel(dim, day)];
    case "person":
      return [{ key: row.person.handle, label: row.person.name }];
    case "project":
      return [
        row.project
          ? { key: row.project.slug, label: row.project.name }
          : missing,
      ];
    case "client":
      return [
        row.client ? { key: row.client.id, label: row.client.name } : missing,
      ];
    case "task":
      return [
        row.task
          ? { key: `Z-${row.task.num}`, label: row.task.title }
          : missing,
      ];
    case "tag":
      return row.entry.tags.length
        ? [...new Set(row.entry.tags)]
            .sort()
            .map((tag) => ({ key: tag, label: tag }))
        : [missing];
    case "description":
      return [
        row.entry.description
          ? { key: row.entry.description, label: row.entry.description }
          : missing,
      ];
    case "billable":
      return [
        {
          key: String(row.entry.billable),
          label: row.entry.billable ? "Billable" : "Non-billable",
        },
      ];
  }
}
type Bounds = { start: number; end: number };
export async function buildReport(
  ctx: RunContext,
  config: Settings,
  entries: EntryRow[],
  bounds: Bounds,
  groups: Dimension[],
  money: boolean,
  round = true,
  includeAgentRuns = false,
  filters: Filters = {},
) {
  if (new Set(groups).size !== groups.length)
    validation("Choose distinct report dimensions.");
  const root = bucket(null, { key: null, label: "Total" });
  const zone = timezone(ctx);
  const calendar = groups.some(
    (dimension) =>
      dimension === "day" || dimension === "week" || dimension === "month",
  );
  for (const row of entries) {
    const start = Math.max(bounds.start, Date.parse(row.entry.startedAt));
    const end = Math.min(bounds.end, spanEnd(row.entry, ctx.now));
    const parts = calendar
      ? segments(start, end, zone)
      : [{ start, end, day: dayAt(start, zone) }];
    for (const part of parts) {
      if (part.end <= part.start) continue;
      const figures = calculations(
        ctx,
        config,
        row,
        round,
        part.start,
        part.end,
      );
      add(
        root,
        { ...figures, agentSeconds: 0 },
        row.entry.id,
        0,
        groups,
        (dim) => labels(row, dim, part.day),
      );
    }
  }
  if (includeAgentRuns && !(await isAreaOn(ctx.db, "runner")))
    throw areaDisabled("runner");
  const agentRuns = includeAgentRuns
    ? await addAgentRuns(ctx, root, bounds, groups, filters)
    : undefined;
  const {
    rows,
    groupBy: _,
    key: __,
    label: ___,
    ...totals
  } = publicBucket(root, money ? config.currency : undefined, includeAgentRuns);
  return { groupBy: groups, rows, totals, ...(agentRuns ? { agentRuns } : {}) };
}

async function addAgentRuns(
  ctx: RunContext,
  root: Bucket,
  bounds: Bounds,
  groups: Dimension[],
  filters: Filters,
) {
  // Person and billing filters have no corresponding attribute in agent run wall time.
  if (
    filters.actors ||
    filters.billable !== undefined ||
    filters.invoiced !== undefined
  )
    return { byTask: [], byProject: [] };
  const zone = timezone(ctx);
  const matches =
    filters.clients &&
    (await Promise.all(filters.clients.map((ref) => getClient(ctx, ref))));
  const runs = await ctx.db
    .select({
      startedAt: s.agentRun.createdAt,
      endedAt: s.agentRun.endedAt,
      task: { id: s.task.id, num: s.task.num, title: s.task.title },
      project: { id: s.project.id, slug: s.project.slug, name: s.project.name },
      client: { id: s.client.id, name: s.client.name },
    })
    .from(s.agentRun)
    .innerJoin(s.task, eq(s.task.id, s.agentRun.taskId))
    .leftJoin(s.project, eq(s.project.id, s.task.projectId))
    .leftJoin(s.client, eq(s.client.id, s.project.clientId))
    .where(
      and(
        lt(s.agentRun.createdAt, iso(bounds.end)),
        or(
          gt(s.agentRun.endedAt, iso(bounds.start)),
          isNull(s.agentRun.endedAt),
        ),
        filters.projects
          ? inArray(s.project.slug, filters.projects)
          : undefined,
        matches
          ? inArray(
              s.client.id,
              matches.map((client) => client.id),
            )
          : undefined,
      ),
    );
  const summaries = new Map<
    number,
    {
      task: (typeof runs)[number]["task"];
      project: (typeof runs)[number]["project"];
      agentSeconds: number;
    }
  >();
  for (const run of runs) {
    if (
      filters.tasks &&
      !filters.tasks.some(
        (ref) => Number(String(ref).replace(/^Z-/i, "")) === run.task.num,
      )
    )
      continue;
    const start = Math.max(bounds.start, Date.parse(run.startedAt));
    const end = Math.min(bounds.end, spanEnd(run, ctx.now));
    if (end <= start) continue;
    const summary = summaries.get(run.task.num) ?? {
      task: run.task,
      project: run.project,
      agentSeconds: 0,
    };
    summary.agentSeconds += elapsed(start, end);
    summaries.set(run.task.num, summary);
    for (const part of segments(start, end, zone))
      add(
        root,
        { ...empty(), agentSeconds: part.seconds },
        undefined,
        0,
        groups,
        (dim) => {
          switch (dim) {
            case "day":
            case "week":
            case "month":
              return [calendarLabel(dim, part.day)];
            case "project":
              return [
                run.project
                  ? { key: run.project.slug, label: run.project.name }
                  : missing,
              ];
            case "client":
              return [
                run.client
                  ? { key: run.client.id, label: run.client.name }
                  : missing,
              ];
            case "task":
              return [{ key: `Z-${run.task.num}`, label: run.task.title }];
            default:
              return [missing];
          }
        },
      );
  }
  const byTask = [...summaries.values()];
  const byProject = new Map<
    string | null,
    { project: (typeof runs)[number]["project"]; agentSeconds: number }
  >();
  for (const { project, agentSeconds } of byTask) {
    const key = project?.id ?? null;
    const total = byProject.get(key) ?? { project, agentSeconds: 0 };
    total.agentSeconds += agentSeconds;
    byProject.set(key, total);
  }
  return { byTask, byProject: [...byProject.values()] };
}
export const report = defineOp({
  name: "time.report",
  kind: "read",
  summary: "Aggregate recorded time by up to three dimensions.",
  input: z.strictObject({
    ...reportFields,
    groupBy,
    finishedOnly: z
      .boolean()
      .optional()
      .describe("Only include completed entries."),
    includeAgentRuns: z
      .boolean()
      .optional()
      .describe("Include agent run wall time as a separate figure."),
  }),
  async handler(
    ctx,
    { from, to, groupBy, rounding, includeAgentRuns, finishedOnly, ...filters },
  ) {
    const config = await settings(ctx);
    const bounds = period(ctx, from, to);
    const entries = await queryEntries(ctx, {
      ...bounds,
      ...filters,
      onlyFinished: finishedOnly,
    });
    return buildReport(
      ctx,
      config,
      entries,
      bounds,
      groupBy,
      await isTimeOwner(ctx),
      rounding,
      includeAgentRuns,
      filters,
    );
  },
});
