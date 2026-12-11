import { t } from "@zack/i18n";
import { eq, sql } from "drizzle-orm";
import type { Db } from "../db/index.ts";
import * as s from "../db/schema.ts";
import { formatNoticeEntry, type NoticeEntry } from "../inbox-copy.ts";
import { resolvedWorkspaceLanguage } from "../language.ts";
import type { AiTier } from "./jobs.ts";
import { noticeOwners, systemAudit } from "./notice.ts";
import { priceOf } from "./prices.ts";
import { AiUnavailable, problemText } from "./problem.ts";
import type { AiProvider, ModelInfo } from "./provider.ts";

/**
 * Each tier follows one model line of the Models API (`line`, which the API
 * says not to infer from the id). Lines outside this map (Fable, Mythos, any
 * new one) are never picked by "newest", whatever their release date.
 */
export const tierLines = {
  fast: "haiku",
  balanced: "sonnet",
  deep: "opus",
} as const satisfies Record<AiTier, string>;

/** Known-good ids used when the Models API cannot be read. */
export const pinnedModels: Record<AiTier, string> = {
  fast: "claude-haiku-5-5",
  balanced: "claude-sonnet-5-5",
  deep: "claude-opus-5-5",
};

export const tierLabels: Record<AiTier, string> = {
  fast: "Fast jobs",
  balanced: "Balanced jobs",
  deep: "Deep jobs",
};

const tierLabelKeys: Record<
  AiTier,
  "serverAi.tierFast" | "serverAi.tierBalanced" | "serverAi.tierDeep"
> = {
  fast: "serverAi.tierFast",
  balanced: "serverAi.tierBalanced",
  deep: "serverAi.tierDeep",
};

/** How long a resolved model is trusted before the Models API is asked again. */
export const resolveEvery = 24 * 60 * 60_000;
/** After a failed lookup, the next attempt waits this long. */
const retryAfterFailure = 15 * 60_000;
/** A model scheduled to retire within this window is no longer chosen. */
const retireMargin = 30 * 24 * 60 * 60_000;

/**
 * What every job may send: the longest extraction chunk with its catalogue,
 * and the largest output cap after one retry (8000 × 1.5).
 */
export const minInputTokens = 100_000;
export const minOutputTokens = 12_000;

/**
 * Whether a model can replace the tier's current one without code changes:
 * same line, active, not about to retire, a known price (so the budget can
 * bound it), room for every job's input and output, and accepting the
 * request every job sends (adaptive thinking, effort "low", structured
 * output).
 */
export function dropIn(model: ModelInfo, tier: AiTier, now: Date) {
  const caps = model.capabilities;
  return (
    model.line === tierLines[tier] &&
    (model.lifecycle ?? "active") === "active" &&
    !model.deprecated_at &&
    (!model.retires_at ||
      Date.parse(model.retires_at) > now.getTime() + retireMargin) &&
    !!priceOf(model.id) &&
    (model.max_input_tokens ?? 0) >= minInputTokens &&
    (model.max_tokens ?? 0) >= minOutputTokens &&
    !!caps?.structured_outputs?.supported &&
    !!caps.effort?.low?.supported &&
    !!caps.thinking?.types?.adaptive?.supported
  );
}

/** Newest drop-in model of the tier's line by release date, if any. */
export function newestModel(models: ModelInfo[], tier: AiTier, now: Date) {
  return models
    .filter((model) => dropIn(model, tier, now))
    .sort(
      (a, b) =>
        Date.parse(b.created_at) - Date.parse(a.created_at) ||
        b.id.localeCompare(a.id),
    )[0];
}

export async function workspaceSettings(db: Db) {
  const where = eq(s.workspaceSetting.id, s.workspaceSettingId);
  const [row] = await db.select().from(s.workspaceSetting).where(where);
  if (row) return row;
  await db.insert(s.workspaceSetting).values({}).onConflictDoNothing();
  const [created] = await db.select().from(s.workspaceSetting).where(where);
  return created;
}

export type Resolved = {
  tier: AiTier;
  model: string;
  origin: "api" | "pinned" | "override" | "none";
  resolvedAt: string | null;
  checkedAt: string | null;
};

const names = new Map<string, string>();
const capabilities = new Map<string, ModelInfo["capabilities"]>();

/**
 * Whether a model accepts a thinking type, from the last Models API answer;
 * before one, only the pinned Sonnet is known to accept "between_tools".
 */
export function acceptsThinking(model: string, type: "between_tools") {
  const caps = capabilities.get(model);
  if (caps) return !!caps.thinking?.types?.[type]?.supported;
  return model === pinnedModels.balanced;
}
/** The API's display name; before the first answer, "Claude Haiku 5.5" from the id. */
const displayName = (id: string) => {
  const known = names.get(id);
  if (known) return known;
  const match = /^claude-([a-z]+)-(\d+)(?:-(\d{1,2}))?(?:-\d{8})?$/u.exec(id);
  if (!match) return id;
  const [, line, major, minor] = match;
  return `Claude ${line[0].toUpperCase()}${line.slice(1)} ${major}${minor ? `.${minor}` : ""}`;
};

/**
 * The model a tier uses now. The owner's override wins; otherwise the stored
 * choice is used for a day, then the Models API is asked again (outside any
 * lock; the lock only applies the answer). When the newest drop-in model of
 * the line changes, the change is audited and the owners get one sentence in
 * their Inbox. Without an answer the tier keeps its last model, or uses the
 * pinned one; with an answer that offers nothing suitable it fails rather
 * than fall back to a model the catalogue rules out.
 */
export async function resolveTier(
  db: Db,
  provider: AiProvider | undefined,
  tier: AiTier,
  now: Date,
): Promise<Resolved> {
  const settings = await workspaceSettings(db);
  const override = settings.aiTierModels[tier];
  const [row] = await db.select().from(s.aiTier).where(eq(s.aiTier.tier, tier));
  if (override)
    return {
      tier,
      model: override,
      origin: "override",
      resolvedAt: row?.resolvedAt ?? null,
      checkedAt: row?.checkedAt ?? null,
    };
  const fresh = (checkedAt: string) =>
    now.getTime() - Date.parse(checkedAt) < resolveEvery;
  const usable = (resolved: Resolved) => {
    if (resolved.origin === "none")
      throw new AiUnavailable("no_model", problemText.no_model);
    return resolved;
  };
  if (row && fresh(row.checkedAt)) return usable({ ...row });

  let models: ModelInfo[] | undefined;
  try {
    models = provider ? await provider.listModels() : undefined;
  } catch {
    models = undefined;
  }
  for (const model of models ?? []) {
    names.set(model.id, model.display_name);
    capabilities.set(model.id, model.capabilities);
  }
  const chosen = models
    ? (newestModel(models, tier, now) ??
      models.find(
        (model) => model.id === pinnedModels[tier] && dropIn(model, tier, now),
      ))
    : undefined;
  const resolved = await db.transaction(async (tx) => {
    // One writer per tier; a caller that waited reuses the fresh answer.
    await tx.execute(
      sql`select pg_advisory_xact_lock(60217011, ${tiers.indexOf(tier)})`,
    );
    const [current] = await tx
      .select()
      .from(s.aiTier)
      .where(eq(s.aiTier.tier, tier));
    if (current && fresh(current.checkedAt)) return { ...current };
    const at = now.toISOString();
    const retryAt = new Date(
      now.getTime() - resolveEvery + retryAfterFailure,
    ).toISOString();
    if (models && !chosen) {
      // Nothing suitable: remembered, so a later failed lookup cannot bring
      // back the model the catalogue ruled out. Asked again soon.
      const none = { origin: "none" as const, checkedAt: retryAt };
      if (current) {
        await tx.update(s.aiTier).set(none).where(eq(s.aiTier.id, current.id));
        return { ...current, ...none };
      }
      const [created] = await tx
        .insert(s.aiTier)
        .values({ tier, model: pinnedModels[tier], resolvedAt: at, ...none })
        .returning();
      return { ...created };
    }
    if (!chosen) {
      // Keep the last answer (also "nothing suitable"); without one, the
      // pinned id. Ask again soon.
      if (current) {
        await tx
          .update(s.aiTier)
          .set({ checkedAt: retryAt })
          .where(eq(s.aiTier.id, current.id));
        return { ...current, checkedAt: retryAt };
      }
      const [created] = await tx
        .insert(s.aiTier)
        .values({
          tier,
          model: pinnedModels[tier],
          origin: "pinned",
          resolvedAt: at,
          checkedAt: retryAt,
        })
        .returning();
      return { ...created };
    }
    const model = chosen.id;
    const origin = "api" as const;
    const audit = systemAudit(tx, now, "ai.resolve");
    const wsLanguage = await resolvedWorkspaceLanguage(tx);
    if (!current) {
      const created = await audit.insert("ai_tier", {
        tier,
        model,
        origin,
        resolvedAt: at,
        checkedAt: at,
      });
      await audit.flush(
        t(wsLanguage, "serverAi.auditTierResolved", {
          tier: t(wsLanguage, tierLabelKeys[tier]),
          model: displayName(model),
        }),
      );
      return { ...created };
    }
    if (current.model === model) {
      await tx
        .update(s.aiTier)
        .set({ checkedAt: at, origin })
        .where(eq(s.aiTier.id, current.id));
      return { ...current, origin, checkedAt: at };
    }
    const updated = await audit.update("ai_tier", current, {
      model,
      origin,
      resolvedAt: at,
      checkedAt: at,
    });
    const notice: NoticeEntry = {
      kind: "ai_tier_changed",
      tier,
      model: displayName(model),
      previous: displayName(current.model),
    };
    await audit.flush(formatNoticeEntry(notice, wsLanguage));
    await noticeOwners(tx, notice, now);
    return { ...updated };
  });
  return usable(resolved);
}

const tiers = Object.keys(tierLines) as AiTier[];
export const allTiers = tiers;

/** Makes every tier ask the Models API on its next call (no network here). */
export async function refreshTiers(db: Db) {
  await db.update(s.aiTier).set({ checkedAt: new Date(0).toISOString() });
}

export { displayName };
