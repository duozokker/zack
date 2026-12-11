import { t } from "@zack/i18n";
import { z } from "zod";
import {
  monthKey,
  softShare,
  spendByJob,
  spentThisMonth,
} from "../ai/budget.ts";
import { type AiJob, aiJobs } from "../ai/jobs.ts";
import {
  allTiers,
  displayName,
  pinnedModels,
  refreshTiers,
  tierLabels,
  workspaceSettings,
} from "../ai/models.ts";
import { priceOf } from "../ai/prices.ts";
import { aiProvider } from "../ai/provider.ts";
import {
  aiProblemText,
  detectAiProblem,
  translateAiProblem,
} from "../ai/run.ts";
import * as s from "../db/schema.ts";
import { validation } from "../errors.ts";
import { resolvedWorkspaceLanguage } from "../language.ts";
import { defineOp, type RunContext } from "./define.ts";
import { owner } from "./fields.ts";

const usd = (micros: number) => Math.round(micros / 10_000) / 100;

async function usage(ctx: RunContext) {
  const settings = await workspaceSettings(ctx.db);
  const spent = await spentThisMonth(ctx.db, ctx.now);
  const budget = settings.aiBudgetCents * 10_000;
  const rows = await ctx.db.select().from(s.aiTier);
  const byJob = new Map(
    (await spendByJob(ctx.db, ctx.now)).map((row) => [row.job, row]),
  );
  const configured = !!aiProvider();
  return {
    month: monthKey(ctx.now),
    budgetUsd: settings.aiBudgetCents / 100,
    spentUsd: usd(spent),
    remainingUsd: usd(Math.max(0, budget - spent)),
    state:
      spent >= budget
        ? ("stopped" as const)
        : spent >= budget * softShare
          ? ("soft" as const)
          : ("ok" as const),
    problem: configured
      ? translateAiProblem(settings.aiProblem, "en")
      : aiProblemText("no_key", "en"),
    problemCode: configured
      ? detectAiProblem(settings.aiProblem)
      : ("no_key" as const),
    problemAt: configured ? settings.aiProblemAt : null,
    tiers: allTiers.map((tier) => {
      const row = rows.find((item) => item.tier === tier);
      const override = settings.aiTierModels[tier] ?? null;
      const model = override ?? row?.model ?? pinnedModels[tier];
      return {
        tier,
        label: tierLabels[tier],
        model,
        name: displayName(model),
        origin: override ? "override" : (row?.origin ?? "pinned"),
        override,
        resolvedAt: row?.resolvedAt ?? null,
        checkedAt: row?.checkedAt ?? null,
      };
    }),
    jobs: (Object.keys(aiJobs) as AiJob[]).map((job) => {
      const spend = byJob.get(job);
      return {
        job,
        label: aiJobs[job].label,
        tier: aiJobs[job].tier,
        calls: spend?.calls ?? 0,
        failed: spend?.failed ?? 0,
        spentUsd: usd(spend?.micros ?? 0),
        models: spend?.models ?? [],
      };
    }),
  };
}

// A function, not a shared schema: a reused schema becomes a $defs
// reference in the advertised JSON schema, which MCP clients cannot resolve.
const modelId = () =>
  z
    .string()
    .trim()
    .regex(
      /^[a-z0-9][a-z0-9.-]{2,80}$/u,
      "Use a model id such as claude-haiku-5-5.",
    )
    .nullable();

/**
 * One operation for the owner's background AI settings: without fields it
 * only shows them, with fields it changes them first.
 */
const aiSettings = defineOp({
  name: "ai.settings",
  mcp: "code-only",
  summary:
    "Owner only. Show background model use (this month's budget and spend per job, the model per tier, any provider problem); optionally set the monthly budget, pin a model per tier (null follows the newest again), or ask the Models API again.",
  kind: "write",
  input: z.strictObject({
    budgetUsd: z
      .number()
      .min(0)
      .max(100_000)
      .optional()
      .describe("Monthly budget in US dollars; 0 turns background AI off."),
    tiers: z
      .strictObject({
        fast: modelId().optional(),
        balanced: modelId().optional(),
        deep: modelId().optional(),
      })
      .optional()
      .describe(
        "Model id per tier (fast, balanced, deep); null removes the pin.",
      ),
    refresh: z
      .boolean()
      .optional()
      .describe("Ask the Models API again on the next call."),
  }),
  // No network here: the handler runs inside the workspace write lock. Pins
  // must be in the price table; `refresh` only marks the tiers stale.
  async handler(ctx, { budgetUsd, tiers, refresh }) {
    owner(ctx);
    const settings = await workspaceSettings(ctx.db);
    const pins = { ...settings.aiTierModels };
    for (const tier of allTiers) {
      const value = tiers?.[tier];
      if (value === null) delete pins[tier];
      else if (value !== undefined) {
        if (!priceOf(value))
          validation(
            `Für ${value} kennt Zack keinen Preis. Wähle ein Modell aus der Preistabelle, zum Beispiel ${pinnedModels[tier]}.`,
          );
        pins[tier] = value;
      }
    }
    if (budgetUsd !== undefined || tiers) {
      await ctx.audit.update("workspace_setting", settings, {
        ...(budgetUsd === undefined
          ? {}
          : { aiBudgetCents: Math.round(budgetUsd * 100) }),
        ...(tiers ? { aiTierModels: pins } : {}),
        // A new budget may lift a stop; the next call sets the problem again.
        ...(budgetUsd === undefined
          ? {}
          : { aiProblem: null, aiProblemAt: null }),
      });
      await ctx.audit.flush(
        t(
          await resolvedWorkspaceLanguage(ctx.db),
          "serverAi.auditSettingsChanged",
        ),
      );
    }
    if (refresh) await refreshTiers(ctx.db);
    return usage(ctx);
  },
});

export const aiOps = [aiSettings] as const;
