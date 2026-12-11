import { and, eq, inArray, isNotNull, isNull, or } from "drizzle-orm";
import { z } from "zod";
import * as s from "../db/schema.ts";
import { formatTimeBudget, type TimeBudgetData } from "../inbox-copy.ts";
import { languageOfActor } from "../language.ts";
import { defineOp, type RunContext } from "../ops/define.ts";
import { getProject, projectRef, stamp } from "../ops/fields.ts";
import { configuredPush, sendPush } from "../push.ts";
import { isTimeOwner, type Settings, settings } from "./access.ts";
import { dayAt, midnight, timezone } from "./calendar.ts";
import { calculations, queryEntries } from "./entries.ts";

export const BUDGET_THRESHOLDS = [75, 90, 100] as const;
export type BudgetThreshold = (typeof BUDGET_THRESHOLDS)[number];

function monthBounds(month: string, zone: string) {
  const [y, m] = month.split("-").map(Number);
  const nextY = m === 12 ? y + 1 : y;
  const nextM = m === 12 ? 1 : m + 1;
  const nextMonth = `${String(nextY).padStart(4, "0")}-${String(nextM).padStart(2, "0")}-01`;
  return {
    start: midnight(`${month}-01`, zone),
    end: midnight(nextMonth, zone),
  };
}

function budgetStatus(
  hoursPercent: number | null,
  moneyPercent: number | null,
): "ok" | "warn75" | "warn90" | "over100" {
  const max = Math.max(hoursPercent ?? 0, moneyPercent ?? 0);
  if (max >= 100) return "over100";
  if (max >= 90) return "warn90";
  if (max >= 75) return "warn75";
  return "ok";
}

export async function projectBudgetUsage(
  ctx: RunContext,
  config: Settings,
  project: Pick<
    typeof s.project.$inferSelect,
    "id" | "slug" | "name" | "budgetMinutes" | "budgetCents" | "budgetMonthly"
  >,
  month: string,
) {
  const zone = timezone(ctx);
  const period = project.budgetMonthly ? month : "total";
  const bounds = project.budgetMonthly ? monthBounds(month, zone) : undefined;
  const rows = await queryEntries(ctx, {
    projects: [project.slug],
    ...(bounds ?? {}),
  });
  let usedSeconds = 0;
  let usedCents = 0;
  for (const row of rows) {
    const values = bounds
      ? calculations(ctx, config, row, true, bounds.start, bounds.end)
      : calculations(ctx, config, row, true);
    usedSeconds += values.seconds;
    usedCents += values.amountCents;
  }
  const budgetSeconds =
    project.budgetMinutes != null && project.budgetMinutes > 0
      ? project.budgetMinutes * 60
      : null;
  const budgetCents =
    project.budgetCents != null && project.budgetCents > 0
      ? project.budgetCents
      : null;
  const hoursPercent = budgetSeconds
    ? Math.round((usedSeconds / budgetSeconds) * 1000) / 10
    : null;
  const moneyPercent = budgetCents
    ? Math.round((usedCents / budgetCents) * 1000) / 10
    : null;
  return {
    period,
    usedSeconds,
    usedCents,
    budgetSeconds,
    budgetCents,
    hoursPercent,
    moneyPercent,
    status: budgetStatus(hoursPercent, moneyPercent),
  };
}

/**
 * Evaluate project budgets and warn active human workspace owners once per
 * threshold (75%, 90%, 100%) per unit (hours / money) and period (total / YYYY-MM).
 */
export async function checkProjectBudgets(
  ctx: RunContext,
  projectIds?: string[],
  flushPerAlert = false,
) {
  const config = await settings(ctx);
  const zone = timezone(ctx);
  const month = dayAt(ctx.now, zone).slice(0, 7);
  const projects = await ctx.db
    .select()
    .from(s.project)
    .where(
      and(
        isNull(s.project.archivedAt),
        or(
          isNotNull(s.project.budgetMinutes),
          isNotNull(s.project.budgetCents),
        ),
        projectIds?.length ? inArray(s.project.id, projectIds) : undefined,
      ),
    );
  if (!projects.length) return { alertsSent: 0 };

  const owners = await ctx.db
    .select({ id: s.actor.id, handle: s.actor.handle })
    .from(s.actor)
    .where(
      and(
        eq(s.actor.role, "owner"),
        eq(s.actor.kind, "human"),
        isNull(s.actor.disabledAt),
        isNull(s.actor.removedAt),
      ),
    );
  if (!owners.length) return { alertsSent: 0 };

  const existing = await ctx.db
    .select()
    .from(s.timeBudgetAlert)
    .where(
      inArray(
        s.timeBudgetAlert.projectId,
        projects.map((p) => p.id),
      ),
    );
  const seen = new Set(
    existing.map((a) => `${a.projectId}:${a.unit}:${a.period}:${a.threshold}`),
  );
  const push = ctx.push ?? configuredPush;
  let alertsSent = 0;

  for (const project of projects) {
    const usage = await projectBudgetUsage(ctx, config, project, month);
    const checks: {
      unit: "hours" | "money";
      used: number;
      limit: number;
      percent: number;
    }[] = [];
    if (usage.budgetSeconds && usage.hoursPercent !== null) {
      checks.push({
        unit: "hours",
        used: usage.usedSeconds,
        limit: usage.budgetSeconds,
        percent: usage.hoursPercent,
      });
    }
    if (usage.budgetCents && usage.moneyPercent !== null) {
      checks.push({
        unit: "money",
        used: usage.usedCents,
        limit: usage.budgetCents,
        percent: usage.moneyPercent,
      });
    }

    for (const check of checks) {
      const newlyCrossed = BUDGET_THRESHOLDS.filter(
        (t) =>
          check.percent >= t &&
          !seen.has(`${project.id}:${check.unit}:${usage.period}:${t}`),
      );
      if (!newlyCrossed.length) continue;

      const inserted: BudgetThreshold[] = [];
      for (const threshold of newlyCrossed) {
        const rows = await ctx.db
          .insert(s.timeBudgetAlert)
          .values({
            projectId: project.id,
            unit: check.unit,
            period: usage.period,
            threshold,
            usedValue: check.used,
            limitValue: check.limit,
            triggeredAt: stamp(ctx),
          })
          .onConflictDoNothing()
          .returning({ threshold: s.timeBudgetAlert.threshold });
        if (rows.length) {
          inserted.push(threshold);
          seen.add(`${project.id}:${check.unit}:${usage.period}:${threshold}`);
        }
      }
      if (!inserted.length) continue;

      // Send one Inbox card & one Push for the highest newly crossed threshold.
      const highest = Math.max(...inserted) as BudgetThreshold;
      const budgetData: TimeBudgetData = {
        projectName: project.name,
        unit: check.unit,
        period: usage.period,
        threshold: highest,
        usedValue: check.used,
        limitValue: check.limit,
        percent: Math.round(check.percent),
        currency: config.currency,
      };

      for (const owner of owners) {
        const ownerLanguage = await languageOfActor(ctx.db, owner.id);
        const { title } = formatTimeBudget(budgetData, ownerLanguage);
        await ctx.audit.insert("inbox_item", {
          kind: "time_budget",
          actorId: owner.id,
          projectId: project.id,
          title,
          meta: {
            projectSlug: project.slug,
            projectName: project.name,
            unit: check.unit,
            period: usage.period,
            monthly: project.budgetMonthly,
            threshold: highest,
            crossedThresholds: inserted,
            usedValue: check.used,
            limitValue: check.limit,
            percent: Math.round(check.percent),
            currency: config.currency,
          },
        });
        if (push) {
          ctx.afterCommit.push((db) =>
            sendPush(db, push, owner.id, (language) => {
              const copy = formatTimeBudget(budgetData, language);
              return {
                title: copy.title,
                body: copy.body,
                path: `/projekte/${project.slug}`,
                tag: `zack-budget-${project.id}-${check.unit}-${usage.period}`,
              };
            }),
          );
        }
      }
      if (flushPerAlert) {
        await ctx.audit.flush(
          `Budgetwarnung (${highest} %) für Projekt ${project.slug}.`,
        );
      }
      alertsSent++;
    }
  }
  return { alertsSent };
}

const budgetsOp = defineOp({
  name: "time.budgets",
  mcp: "code-only",
  kind: "read",
  summary:
    "List project budgets (hours and money, total or monthly), current usage and threshold warnings.",
  input: z.strictObject({
    project: projectRef.optional(),
    month: z
      .string()
      .regex(/^\d{4}-\d{2}$/)
      .optional()
      .describe(
        "Calendar month YYYY-MM for monthly budgets (defaults to current month).",
      ),
  }),
  async handler(ctx, { project: slug, month }) {
    const config = await settings(ctx);
    const money = await isTimeOwner(ctx);
    const targetMonth = month ?? dayAt(ctx.now, timezone(ctx)).slice(0, 7);
    const selected = slug ? await getProject(ctx, slug) : undefined;
    const projects = selected
      ? [selected]
      : await ctx.db
          .select()
          .from(s.project)
          .where(
            and(
              isNull(s.project.archivedAt),
              or(
                isNotNull(s.project.budgetMinutes),
                isNotNull(s.project.budgetCents),
              ),
            ),
          )
          .orderBy(s.project.sort, s.project.name);

    if (!projects.length) return { month: targetMonth, projects: [] };
    const alerts = await ctx.db
      .select()
      .from(s.timeBudgetAlert)
      .where(
        inArray(
          s.timeBudgetAlert.projectId,
          projects.map((p) => p.id),
        ),
      );
    const clients = await ctx.db
      .select({ id: s.client.id, name: s.client.name })
      .from(s.client);
    const clientMap = new Map(clients.map((c) => [c.id, c.name]));

    const items = [];
    for (const project of projects) {
      const usage = await projectBudgetUsage(ctx, config, project, targetMonth);
      const projectAlerts = alerts
        .filter(
          (a) =>
            a.projectId === project.id &&
            a.period === usage.period &&
            (money || a.unit === "hours"),
        )
        .sort((a, b) => a.threshold - b.threshold)
        .map((a) => ({
          unit: a.unit,
          threshold: a.threshold,
          triggeredAt: a.triggeredAt,
        }));
      items.push({
        id: project.id,
        slug: project.slug,
        name: project.name,
        clientName: project.clientId
          ? (clientMap.get(project.clientId) ?? null)
          : null,
        monthly: project.budgetMonthly,
        period: usage.period,
        budgetMinutes: project.budgetMinutes,
        usedSeconds: usage.usedSeconds,
        hoursPercent: usage.hoursPercent,
        status: money ? usage.status : budgetStatus(usage.hoursPercent, null),
        alerts: projectAlerts,
        ...(money
          ? {
              budgetCents: project.budgetCents,
              usedCents: usage.usedCents,
              moneyPercent: usage.moneyPercent,
              currency: config.currency,
            }
          : {}),
      });
    }
    return { month: targetMonth, projects: items };
  },
});

export const budgetOps = [budgetsOp] as const;
