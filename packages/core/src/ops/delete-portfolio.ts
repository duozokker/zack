import { and, eq, inArray, isNull, notInArray, or, sql } from "drizzle-orm";
import { z } from "zod";
import { readAreas } from "../areas.ts";
import { recordIsVisible, requireRecordChange } from "../db/record-areas.ts";
import * as s from "../db/schema.ts";
import { found } from "../errors.ts";
import {
  canSeeMeeting,
  inMeetingHistory,
  meetingEvents,
} from "../meetings/visibility.ts";
import { defineOp, type RunContext } from "./define.ts";
import { blocked, counted, Deletion, dryRun } from "./deletion.ts";
import { human, owner, recordId } from "./fields.ts";

export async function portfolioDependencies(ctx: RunContext, refs: string[]) {
  const [links, wins] = await Promise.all([
    ctx.db.query.portfolioLink.findMany({
      where: or(
        inArray(s.portfolioLink.from, refs),
        inArray(s.portfolioLink.to, refs),
      ),
    }),
    ctx.db.query.win.findMany({ where: inArray(s.win.of, refs) }),
  ]);
  return { links, wins };
}

export async function planPortfolioReferences(
  ctx: RunContext,
  plan: Deletion,
  refs: string[],
  { links, wins }: Awaited<ReturnType<typeof portfolioDependencies>>,
  target?: string,
) {
  const areas = await readAreas(ctx.db);
  for (const link of links)
    await requireRecordChange(
      ctx.db,
      async () => areas,
      "portfolio_link",
      link,
    );
  for (const win of wins)
    await requireRecordChange(ctx.db, async () => areas, "win", win);
  if (target) {
    const linksAtTarget = await portfolioDependencies(ctx, [target]);
    const handled = new Set(links.map(({ id }) => id));
    const key = (from: string, to: string, label: string) =>
      JSON.stringify([from, to, label]);
    const occupied = new Map(
      linksAtTarget.links
        .filter(({ id }) => !handled.has(id))
        .map((row) => [key(row.from, row.to, row.label), row.id]),
    );
    const edited = links.map((row) => ({
      row,
      from: refs.includes(row.from) ? target : row.from,
      to: refs.includes(row.to) ? target : row.to,
    }));
    const collisions = new Set<string>();
    for (const { row, from, to } of edited) {
      const match = key(from, to, row.label);
      const prior = occupied.get(match);
      if (from === to || prior) collisions.add(row.id);
      if (prior) collisions.add(prior);
      occupied.set(match, row.id);
    }
    if (collisions.size)
      blocked(
        "Remove conflicting portfolio connections before moving this project.",
        [counted("portfolio connections", [...collisions])],
        [...collisions]
          .slice(0, 5)
          .map((id) => ({ op: "link.remove", input: { id, dryRun: true } })),
      );
    plan.add(
      "moved",
      "portfolio_link",
      links.map(({ id }) => id),
      async () => {
        for (const { row, from, to } of edited)
          await ctx.audit.update("portfolio_link", row, { from, to });
      },
    );
  } else plan.remove("portfolio_link", links);
  plan.add(
    "moved",
    "win",
    wins.map(({ id }) => id),
    async () => {
      for (const win of wins)
        await ctx.audit.update("win", win, { of: target ?? null });
    },
  );
}

export async function projectDependencies(
  ctx: RunContext,
  ids: string[],
  refs: string[],
) {
  const slugs = refs.map((ref) => ref.slice("project:".length));
  const [ideas, assets, routines, portfolio, suggestions] = await Promise.all([
    ctx.db.query.idea.findMany({
      where: or(
        inArray(s.idea.projectId, ids),
        inArray(s.idea.promotedProjectId, ids),
      ),
    }),
    ctx.db.query.asset.findMany({ where: inArray(s.asset.projectId, ids) }),
    ctx.db.query.routine.findMany({ where: inArray(s.routine.projectId, ids) }),
    portfolioDependencies(ctx, refs),
    ctx.db.query.portfolioSuggestion.findMany({
      where: and(
        isNull(s.portfolioSuggestion.resolvedAt),
        or(
          inArray(sql`${s.portfolioSuggestion.input}->>'project'`, slugs),
          inArray(sql`${s.portfolioSuggestion.input}->>'of'`, refs),
          inArray(sql`${s.portfolioSuggestion.base}->>'projectId'`, ids),
        ),
      ),
    }),
  ]);
  return { ideas, assets, routines, suggestions, ...portfolio };
}

export async function projectDependencyCounts(
  ctx: RunContext,
  deps: Awaited<ReturnType<typeof projectDependencies>>,
) {
  const areas = await readAreas(ctx.db);
  const visible = async <T extends s.Snapshot>(
    entity: string,
    items: T[],
    ref: (row: T) => string,
  ) =>
    (
      await Promise.all(
        items.map(async (row) =>
          (await recordIsVisible(ctx.db, areas, entity, row)) ? ref(row) : null,
        ),
      )
    ).filter((value) => value !== null);
  return [
    counted(
      "ideas",
      await visible("idea", deps.ideas, ({ num }) => `I-${num}`),
    ),
    counted(
      "assets",
      await visible("asset", deps.assets, ({ title }) => title),
    ),
    counted(
      "routines",
      deps.routines.map(({ title }) => title),
    ),
    counted(
      "portfolio connections",
      await visible("portfolio_link", deps.links, ({ id }) => id),
    ),
    counted("wins", await visible("win", deps.wins, ({ id }) => id)),
  ].filter(({ count }) => count);
}

export async function planProjectReferences(
  ctx: RunContext,
  plan: Deletion,
  projects: (typeof s.project.$inferSelect)[],
  deps: Awaited<ReturnType<typeof projectDependencies>>,
  target?: typeof s.project.$inferSelect,
) {
  const areas = await readAreas(ctx.db);
  for (const idea of deps.ideas)
    await requireRecordChange(ctx.db, async () => areas, "idea", idea);
  for (const asset of deps.assets)
    await requireRecordChange(ctx.db, async () => areas, "asset", asset);
  const slugs = new Map(projects.map(({ id, slug }) => [id, slug]));
  const removed = (id: string | null) => id !== null && slugs.has(id);
  plan.add(
    "moved",
    "idea",
    deps.ideas.map(({ num }) => `I-${num}`),
    async () => {
      for (const idea of deps.ideas)
        await ctx.audit.update("idea", idea, {
          projectId: removed(idea.projectId)
            ? (target?.id ?? null)
            : idea.projectId,
          promotedProjectId: removed(idea.promotedProjectId)
            ? (target?.id ?? null)
            : idea.promotedProjectId,
          promotedSlug:
            idea.promotedSlug ??
            (idea.promotedProjectId
              ? slugs.get(idea.promotedProjectId)
              : undefined),
        });
    },
  );
  plan.add(
    "moved",
    "asset",
    deps.assets.map(({ title }) => title),
    async () => {
      for (const asset of deps.assets)
        await ctx.audit.update("asset", asset, {
          projectId: target?.id ?? null,
        });
    },
  );
  await planPortfolioReferences(
    ctx,
    plan,
    projects.map(({ slug }) => `project:${slug}`),
    deps,
    target && `project:${target.slug}`,
  );
  await removePendingSuggestions(ctx, plan, deps.suggestions);
  // Meetings stay; their filing follows the move or is cleared, each in its
  // owner's history with its source. Only meetings the caller may see are
  // named (by ID); the rest move unseen, and series are never named.
  const projectIds = [...slugs.keys()];
  const [meetings, series] = await Promise.all([
    ctx.db.query.meeting.findMany({
      where: inArray(s.meeting.projectId, projectIds),
    }),
    ctx.db.query.meetingSeries.findMany({
      where: inArray(s.meetingSeries.projectId, projectIds),
    }),
  ]);
  const move = async (meeting: (typeof meetings)[number]) =>
    inMeetingHistory(
      ctx.audit,
      meetingEvents(meeting),
      "Meeting mit dem Projekt verschoben.",
      async (audit) => {
        await audit.update("meeting", meeting, {
          projectId: target?.id ?? null,
        });
        const source = meeting.sourceId
          ? await ctx.db.query.source.findFirst({
              where: eq(s.source.id, meeting.sourceId),
            })
          : undefined;
        if (source)
          await audit.update("source", source, {
            projectId: target?.id ?? null,
          });
      },
    );
  const viewer = ctx.actor.ownerId ?? ctx.actor.id;
  const seen = meetings.filter((meeting) => canSeeMeeting(viewer, meeting));
  const unseen = meetings.filter((meeting) => !seen.includes(meeting));
  plan.add(
    "moved",
    target ? "meetings" : "meetings unfiled",
    seen.map(({ id }) => id),
    async () => {
      for (const meeting of seen) await move(meeting);
    },
  );
  if (unseen.length || series.length)
    plan.quietly(async () => {
      for (const meeting of unseen) await move(meeting);
      for (const row of series)
        await inMeetingHistory(
          ctx.audit,
          [row.ownerId],
          "Meeting-Reihe mit dem Projekt verschoben.",
          (audit) =>
            audit.update("meeting_series", row, {
              projectId: target?.id ?? null,
            }),
        );
    });
  if (target) {
    plan.add(
      "moved",
      "routine",
      deps.routines.map(({ title }) => title),
      async () => {
        for (const routine of deps.routines)
          await ctx.audit.update("routine", routine, { projectId: target.id });
      },
    );
  } else {
    plan.remove(
      "routine_run",
      await ctx.db.query.routineRun.findMany({
        where: inArray(
          s.routineRun.routineId,
          deps.routines.map(({ id }) => id),
        ),
      }),
    );
    plan.remove("routine", deps.routines, ({ title }) => title);
  }
}

export async function removePendingSuggestions(
  ctx: RunContext,
  plan: Deletion,
  suggestions: (typeof s.portfolioSuggestion.$inferSelect)[],
) {
  plan.remove(
    "inbox_item",
    await ctx.db.query.inboxItem.findMany({
      where: inArray(
        s.inboxItem.portfolioSuggestionId,
        suggestions.map(({ id }) => id),
      ),
    }),
  );
  plan.remove("portfolio_suggestion", suggestions);
}

export async function planSourceReferences(
  ctx: RunContext,
  plan: Deletion,
  sourceIds: string[],
  removedSuggestions: string[] = [],
) {
  const [ideas, wins, suggestions] = await Promise.all([
    ctx.db.query.idea.findMany({ where: inArray(s.idea.sourceId, sourceIds) }),
    ctx.db.query.win.findMany({ where: inArray(s.win.sourceId, sourceIds) }),
    ctx.db.query.portfolioSuggestion.findMany({
      where: and(
        inArray(s.portfolioSuggestion.sourceId, sourceIds),
        notInArray(s.portfolioSuggestion.id, removedSuggestions),
      ),
    }),
  ]);
  const meetings = await ctx.db.query.meeting.findMany({
    where: inArray(s.meeting.sourceId, sourceIds),
  });
  const detach = async (meeting: (typeof meetings)[number]) => {
    const current = await ctx.db.query.meeting.findFirst({
      where: eq(s.meeting.id, meeting.id),
    });
    if (current)
      await inMeetingHistory(
        ctx.audit,
        meetingEvents(current),
        "Meeting von der Quelle gelöst.",
        (audit) => audit.update("meeting", current, { sourceId: null }),
      );
  };
  const viewer = ctx.actor.ownerId ?? ctx.actor.id;
  const seen = meetings.filter((meeting) => canSeeMeeting(viewer, meeting));
  plan.add(
    "moved",
    "meetings detached from source",
    seen.map(({ id }) => id),
    async () => {
      for (const meeting of seen) await detach(meeting);
    },
  );
  const unseen = meetings.filter((meeting) => !seen.includes(meeting));
  if (unseen.length)
    plan.quietly(async () => {
      for (const meeting of unseen) await detach(meeting);
    });
  plan.add(
    "moved",
    "ideas detached from source",
    ideas.map(({ num }) => `I-${num}`),
    async () => {
      for (const idea of ideas) {
        const current = await ctx.db.query.idea.findFirst({
          where: eq(s.idea.id, idea.id),
        });
        if (current)
          await ctx.audit.update("idea", current, { sourceId: null });
      }
    },
  );
  plan.add(
    "moved",
    "wins detached from source",
    wins.map(({ id }) => id),
    async () => {
      for (const win of wins) {
        // A project cascade may already have updated the win's portfolio reference.
        const current = await ctx.db.query.win.findFirst({
          where: eq(s.win.id, win.id),
        });
        if (current) await ctx.audit.update("win", current, { sourceId: null });
      }
    },
  );
  plan.add(
    "moved",
    "suggestions detached from source",
    suggestions.map(({ id }) => id),
    async () => {
      for (const suggestion of suggestions)
        await ctx.audit.update("portfolio_suggestion", suggestion, {
          sourceId: null,
        });
    },
  );
}

const assetDelete = defineOp({
  name: "asset.delete",
  mcp: "code-only",
  summary:
    "Human only. Delete an archived Asse entry and its metrics and connections. Keep linked routines and wins. Preview with dryRun.",
  kind: "destructive",
  positional: ["id"],
  input: z.strictObject({ id: recordId, dryRun }),
  async handler(ctx, { id, dryRun }) {
    human(ctx);
    const asset = found(
      await ctx.db.query.asset.findFirst({ where: eq(s.asset.id, id) }),
      "Asse entry",
    );
    if (!asset.archivedAt)
      blocked(
        "Archive the Asse entry first.",
        [counted("assets", [asset.title])],
        [{ op: "asset.archive", input: { id } }],
      );
    const plan = new Deletion(ctx, id, dryRun);
    const refs = [`asset:${id}`];
    await planPortfolioReferences(
      ctx,
      plan,
      refs,
      await portfolioDependencies(ctx, refs),
    );
    const [wins, routines, suggestions] = await Promise.all([
      ctx.db.query.win.findMany({ where: eq(s.win.contactId, id) }),
      ctx.db.query.routine.findMany({ where: eq(s.routine.assetId, id) }),
      ctx.db.query.portfolioSuggestion.findMany({
        where: and(
          isNull(s.portfolioSuggestion.resolvedAt),
          sql`${s.portfolioSuggestion.input}->>'id' = ${id}`,
        ),
      }),
    ]);
    plan.add(
      "moved",
      "wins detached from contact",
      wins.map(({ id }) => id),
      async () => {
        for (const win of wins) {
          const current = await ctx.db.query.win.findFirst({
            where: eq(s.win.id, win.id),
          });
          if (current)
            await ctx.audit.update("win", current, { contactId: null });
        }
      },
    );
    plan.add(
      "moved",
      "routines detached from asset",
      routines.map(({ title }) => title),
      async () => {
        for (const routine of routines)
          await ctx.audit.update("routine", routine, { assetId: null });
      },
    );
    await removePendingSuggestions(ctx, plan, suggestions);
    plan.remove(
      "asset_metric",
      await ctx.db.query.assetMetric.findMany({
        where: eq(s.assetMetric.assetId, id),
      }),
      ({ label }) => label,
    );
    plan.remove("asset", [asset], ({ title }) => title);
    return plan.finish("Deleted Asse entry.", { entity: "asset", id });
  },
});

const metricDelete = defineOp({
  name: "asset.metric_delete",
  summary:
    "Delete a dated Asse metric you recorded or remove one as workspace owner. Preview with dryRun.",
  kind: "destructive",
  positional: ["id"],
  input: z.strictObject({ id: recordId, dryRun }),
  async handler(ctx, { id, dryRun }) {
    const row = found(
      await ctx.db.query.assetMetric.findFirst({
        where: eq(s.assetMetric.id, id),
      }),
      "Metric",
    );
    if (row.createdBy !== ctx.actor.id) owner(ctx);
    const plan = new Deletion(ctx, id, dryRun);
    plan.remove("asset_metric", [row], ({ label }) => label);
    return plan.finish("Deleted Asse metric.");
  },
});

export const deletePortfolioOps = [assetDelete, metricDelete] as const;
