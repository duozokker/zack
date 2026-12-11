import { t } from "@zack/i18n";
import {
  and,
  asc,
  count,
  desc,
  eq,
  inArray,
  isNull,
  lte,
  ne,
  or,
  sql,
} from "drizzle-orm";
import { alias } from "drizzle-orm/pg-core";
import { z } from "zod";
import { isAreaOn } from "../areas.ts";
import type { Db } from "../db/index.ts";
import * as s from "../db/schema.ts";
import { conflict, forbidden, found, validation } from "../errors.ts";
import { resolvedWorkspaceLanguage } from "../language.ts";
import { configuredPush, sendPush } from "../push.ts";
import { agentCommentRule } from "../rules.ts";
import { textLimits } from "../text-limits.ts";
import {
  defineOp,
  idempotencyKey,
  type OpContext,
  type RunContext,
} from "./define.ts";
import { Deletion, dryRun } from "./deletion.ts";
import {
  actorRef,
  checkText,
  date,
  daysAfter,
  getActor,
  getIdea,
  getProject,
  human,
  ideaNo,
  ideaRef,
  limit,
  projectRef,
  recordId,
  searchLike,
  slug,
  stamp,
  today,
  workspaceUrl,
} from "./fields.ts";
import { handleBase } from "./people.ts";
import {
  builtInPlaybooks,
  resolveBuiltInExperimentField,
  resolvePlaybookForLanguage,
} from "./playbooks-builtin.ts";
import { createTask } from "./tasks.ts";

export type Idea = typeof s.idea.$inferSelect;
export type Assumption = typeof s.assumption.$inferSelect;
export type Experiment = typeof s.experiment.$inferSelect;
export type Evidence = typeof s.evidence.$inferSelect;
export type Playbook = typeof s.playbook.$inferSelect;

const openStages = ["funke", "auswahl", "validierung"] as const;
const decidedStages = ["bauen", "geparkt", "verworfen"] as const;

const kindOrder: Record<Assumption["kind"], number> = {
  wollen: 0,
  zahlen: 1,
  bauen: 2,
};

export function rankAssumptions<
  T extends Pick<
    Assumption,
    "id" | "state" | "importance" | "uncertainty" | "kind" | "createdAt"
  >,
>(rows: T[]) {
  const open = rows.filter((row) => row.state === "offen");
  const sortedOpen = [...open].sort((a, b) => {
    const scoreA =
      (a.importance === "hoch" ? 2 : 0) + (a.uncertainty === "hoch" ? 1 : 0);
    const scoreB =
      (b.importance === "hoch" ? 2 : 0) + (b.uncertainty === "hoch" ? 1 : 0);
    if (scoreB !== scoreA) return scoreB - scoreA;
    const kindDiff = kindOrder[a.kind] - kindOrder[b.kind];
    if (kindDiff !== 0) return kindDiff;
    return a.createdAt.localeCompare(b.createdAt);
  });
  const riskiestId = sortedOpen[0]?.id ?? null;
  return {
    riskiestId,
    items: rows.map((row) => ({
      ...row,
      isRiskiest: row.id === riskiestId,
    })),
  };
}

export function shouldWarnPrototype(
  assumptions: Pick<
    Assumption,
    "id" | "state" | "importance" | "uncertainty" | "kind" | "createdAt"
  >[],
  evidenceRows: Pick<Evidence, "assumptionId" | "verdict">[],
) {
  const { riskiestId } = rankAssumptions(assumptions);
  const riskiest = assumptions.find((a) => a.id === riskiestId);
  if (riskiest?.kind === "bauen") return false;
  const wollenIds = new Set(
    assumptions.filter((a) => a.kind === "wollen").map((a) => a.id),
  );
  const hasWollenSupport = evidenceRows.some(
    (item) =>
      item.verdict === "stuetzt" &&
      item.assumptionId !== null &&
      wollenIds.has(item.assumptionId),
  );
  return !hasWollenSupport;
}

export function suggestedNextStepFor(
  assumptions: Pick<
    Assumption,
    "id" | "state" | "importance" | "uncertainty" | "kind" | "createdAt"
  >[],
  experiments: Pick<Experiment, "playbookSlug" | "state">[],
  evidenceRows: Pick<Evidence, "verdict" | "strength">[],
) {
  const running = experiments.find((e) => e.state === "laeuft");
  if (running) {
    return {
      playbook: null as string | null,
      label: "Laufendes Experiment auswerten",
      reason: "Zuerst das aktive Experiment abschließen und Belege sichern.",
    };
  }
  const doneSlugs = new Set(
    experiments
      .filter((e) => e.state === "beendet" && e.playbookSlug)
      .map((e) => e.playbookSlug as string),
  );
  const { riskiestId } = rankAssumptions(assumptions);
  const riskiest = assumptions.find((a) => a.id === riskiestId);
  if (!riskiest) {
    if (assumptions.length === 0) {
      return {
        playbook: "markt-wettbewerbscheck",
        label: "Markt- und Wettbewerbscheck starten",
        reason:
          "Schnell prüfen, ob andere für das Problem zahlen, und die erste Annahme notieren.",
      };
    }
    const strongSupports = evidenceRows.filter(
      (e) => e.strength === "einsatz" && e.verdict === "stuetzt",
    ).length;
    return {
      playbook: strongSupports > 0 ? "vorverkauf-pilot" : null,
      label:
        strongSupports > 0
          ? "Vorverkauf / Pilot starten oder entscheiden"
          : "Entscheidung treffen",
      reason: "Keine offenen Annahmen mehr. Zeit für ein klares Urteil.",
    };
  }
  if (riskiest.kind === "wollen") {
    if (!doneSlugs.has("markt-wettbewerbscheck") && evidenceRows.length === 0) {
      return {
        playbook: "markt-wettbewerbscheck",
        label: "Markt- und Wettbewerbscheck",
        reason:
          "Günstigster erster Schritt, bevor Gespräche oder Seiten starten.",
      };
    }
    if (!doneSlugs.has("bekannte-fragen")) {
      return {
        playbook: "bekannte-fragen",
        label: "Bekannte fragen",
        reason: "Prüft die riskanteste „Wollen sie es?“-Annahme im Gespräch.",
      };
    }
    return {
      playbook: "landingpage-test",
      label: "Landingpage-Test",
      reason: "Prüft echtes Interesse bei Fremden mit sichtbarem Preis.",
    };
  }
  if (riskiest.kind === "zahlen") {
    if (!doneSlugs.has("anzeigen-preistest")) {
      return {
        playbook: "anzeigen-preistest",
        label: "Anzeigen- und Preistest",
        reason: "Misst Klicks auf einen echten Preis bei kleinem Budget.",
      };
    }
    return {
      playbook: "vorverkauf-pilot",
      label: "Vorverkauf / Pilot",
      reason: "Der härteste Test für Zahlungsbereitschaft.",
    };
  }
  return {
    playbook: "prototyp-48h",
    label: "Prototyp in 48 Stunden",
    reason: "Klärung der riskantesten technischen Annahme in enger Zeitbox.",
  };
}

async function getPlaybook(ctx: OpContext, playbookSlug: string) {
  const [row] = await ctx.db
    .select()
    .from(s.playbook)
    .where(eq(s.playbook.slug, playbookSlug));
  return found(row, "Playbook");
}

function slugifyIdea(title: string, num: number) {
  return handleBase(title).slice(0, 60).replace(/-+$/g, "") || `idee-${num}`;
}

function ideaPath(num: number, anchor?: string) {
  return `/ideen/I-${num}${anchor ? `#${anchor}` : ""}`;
}

const playbookPath = (slug: string) =>
  `/ideen?ansicht=vorlagen#playbook-${slug}`;

function oneOrMany<T extends z.ZodType>(item: T, max?: number) {
  const list = z.array(item);
  return z
    .union([max === undefined ? list : list.max(max), item])
    .transform((value) => (Array.isArray(value) ? value : [value]));
}

export async function notifyIdeaInbox(
  ctx: RunContext,
  params: {
    kind: "experiment_due" | "idea_revisit" | "idea_draft" | "idea_suggestion";
    actorId: string | null;
    ideaId: string;
    ideaNum: number;
    ideaTitle: string;
    experimentId?: string;
    ideaCommentId?: string;
    initiatorId?: string;
  },
) {
  if (!params.actorId) return;
  const push = ctx.push ?? configuredPush;
  const initiator = params.initiatorId ?? ctx.actor.id;
  if (push && params.actorId !== initiator) {
    const titles = {
      experiment_due: "push.experimentDue",
      idea_revisit: "push.ideaRevisitShort",
      idea_draft: "push.ideaDraftShort",
      idea_suggestion: "push.ideaSuggestionShort",
    } as const;
    ctx.afterCommit.push(async (db) => {
      if (!(await isAreaOn(db, "ideas"))) return;
      await sendPush(db, push, params.actorId as string, (language) => ({
        title: t(language, titles[params.kind]),
        body: `I-${params.ideaNum} · ${params.ideaTitle}`,
        path: `/ideen/I-${params.ideaNum}`,
        tag: `zack-idea-${params.ideaNum}-${params.kind}`,
      }));
    });
  }
  return ctx.audit.insert("inbox_item", {
    actorId: params.actorId,
    kind: params.kind,
    ideaId: params.ideaId,
    experimentId: params.experimentId,
    ideaCommentId: params.ideaCommentId,
  });
}

export async function clearIdeaInbox(
  ctx: RunContext,
  filter: {
    kind: "experiment_due" | "idea_revisit" | "idea_draft" | "idea_suggestion";
    ideaId?: string;
    experimentId?: string;
    ideaCommentId?: string;
    action: string;
  },
) {
  const rows = await ctx.db
    .select()
    .from(s.inboxItem)
    .where(
      and(
        eq(s.inboxItem.kind, filter.kind),
        isNull(s.inboxItem.clearedAt),
        filter.ideaId ? eq(s.inboxItem.ideaId, filter.ideaId) : undefined,
        filter.experimentId
          ? eq(s.inboxItem.experimentId, filter.experimentId)
          : undefined,
        filter.ideaCommentId
          ? eq(s.inboxItem.ideaCommentId, filter.ideaCommentId)
          : undefined,
      ),
    );
  for (const row of rows) {
    await ctx.audit.update("inbox_item", row, {
      clearedAt: stamp(ctx),
      action: filter.action,
    });
  }
}

async function resetSweepCycle(
  ctx: RunContext,
  filter: {
    kind: "experiment_due" | "idea_revisit";
    ideaId?: string;
    experimentId?: string;
  },
) {
  const [latest] = await ctx.db
    .select()
    .from(s.inboxItem)
    .where(
      and(
        eq(s.inboxItem.kind, filter.kind),
        filter.ideaId ? eq(s.inboxItem.ideaId, filter.ideaId) : undefined,
        filter.experimentId
          ? eq(s.inboxItem.experimentId, filter.experimentId)
          : undefined,
      ),
    )
    .orderBy(desc(s.inboxItem.createdAt))
    .limit(1);
  if (
    latest &&
    (latest.clearedAt === null || latest.action !== "rescheduled")
  ) {
    await ctx.audit.update("inbox_item", latest, {
      clearedAt: latest.clearedAt ?? stamp(ctx),
      action: "rescheduled",
    });
  }
}

async function resolveOwnerId(
  ctx: OpContext,
  handle?: string | null,
): Promise<string | null> {
  if (handle === null) return null;
  if (handle) {
    const person = await getActor(ctx, handle);
    if (person.kind !== "human")
      validation("An idea owner must be a human actor.");
    return person.id;
  }
  if (ctx.actor.kind === "human") return ctx.actor.id;
  return ctx.actor.ownerId ?? null;
}

async function resolveDefaultAgentHandle(
  ctx: OpContext,
  ownerId: string | null,
): Promise<string | null> {
  if (ownerId) {
    const [owned] = await ctx.db
      .select({ handle: s.actor.handle })
      .from(s.actor)
      .where(
        and(
          eq(s.actor.kind, "agent"),
          eq(s.actor.ownerId, ownerId),
          isNull(s.actor.disabledAt),
        ),
      )
      .orderBy(asc(s.actor.createdAt))
      .limit(1);
    if (owned) return owned.handle;
  }
  const [anyAgent] = await ctx.db
    .select({ handle: s.actor.handle })
    .from(s.actor)
    .where(
      and(
        eq(s.actor.kind, "agent"),
        isNull(s.actor.disabledAt),
        ne(s.actor.name, "Zack KI"),
      ),
    )
    .orderBy(asc(s.actor.createdAt))
    .limit(1);
  return anyAgent?.handle ?? null;
}

async function resolveHumanRecipient(
  ctx: OpContext,
  ...candidates: Array<string | null | undefined>
): Promise<string | null> {
  const ids = candidates.filter((id): id is string => Boolean(id));
  if (ids.length > 0) {
    const rows = await ctx.db
      .select({ id: s.actor.id, kind: s.actor.kind })
      .from(s.actor)
      .where(and(inArray(s.actor.id, ids), isNull(s.actor.disabledAt)));
    for (const id of ids) {
      if (rows.some((r) => r.id === id && r.kind === "human")) return id;
    }
  }
  const [fallback] = await ctx.db
    .select({ id: s.actor.id })
    .from(s.actor)
    .where(and(eq(s.actor.kind, "human"), isNull(s.actor.disabledAt)))
    .orderBy(asc(s.actor.createdAt))
    .limit(1);
  return fallback?.id ?? null;
}

const shortText = z
  .string()
  .trim()
  .max(textLimits.ideaShort[0])
  .nullable()
  .optional();
const tagsSchema = oneOrMany(z.string().trim().min(1).max(60), 20)
  .optional()
  .describe("Tag or tags.");

const ideaCreate = defineOp({
  name: "idea.create",
  summary: "Capture an idea. Agent submissions enter as Funke drafts.",
  kind: "write",
  positional: ["title"],
  input: z.strictObject({
    idempotencyKey: idempotencyKey.optional(),
    title: z
      .string()
      .trim()
      .min(1)
      .max(textLimits.ideaTitle[0])
      .describe("Short idea title."),
    summary: shortText.describe("Optional 1–2 sentence problem pitch."),
    briefForWhom: shortText.describe("For whom?"),
    briefProblem: shortText.describe("Which problem?"),
    briefToday: shortText.describe("How do they solve it today?"),
    briefSolution: shortText.describe("Our solution in one sentence."),
    briefWhyNow: shortText.describe("Why us, why now?"),
    notesMd: z
      .string()
      .nullable()
      .optional()
      .describe("Optional Markdown notes."),
    owner: actorRef
      .nullable()
      .optional()
      .describe("Human owner handle (defaults to creator or agent owner)."),
    project: projectRef
      .nullable()
      .optional()
      .describe("Optional linked project slug."),
    stage: z
      .enum(openStages)
      .optional()
      .describe("Initial stage (default funke)."),
    tags: tagsSchema,
  }),
  async handler(ctx, input) {
    checkText(ctx, "ideaTitle", input.title);
    checkText(ctx, "ideaShort", input.summary);
    checkText(ctx, "ideaShort", input.briefForWhom);
    checkText(ctx, "ideaShort", input.briefProblem);
    checkText(ctx, "ideaShort", input.briefToday);
    checkText(ctx, "ideaShort", input.briefSolution);
    checkText(ctx, "ideaShort", input.briefWhyNow);
    checkText(ctx, "ideaNotes", input.notesMd);
    const ownerId = await resolveOwnerId(ctx, input.owner);
    const project = input.project ? await getProject(ctx, input.project) : null;
    const isAgent = ctx.actor.kind === "agent";
    const row = await ctx.audit.insert("idea", {
      title: input.title,
      summary: input.summary ?? null,
      briefForWhom: input.briefForWhom ?? null,
      briefProblem: input.briefProblem ?? null,
      briefToday: input.briefToday ?? null,
      briefSolution: input.briefSolution ?? null,
      briefWhyNow: input.briefWhyNow ?? null,
      notesMd: input.notesMd ?? null,
      stage: isAgent ? "funke" : (input.stage ?? "funke"),
      draft: isAgent,
      ownerId,
      creatorId: ctx.actor.id,
      projectId: project?.id ?? null,
      tags: input.tags ?? [],
      updatedAt: stamp(ctx),
    });
    if (isAgent) {
      const recipientId = await resolveHumanRecipient(
        ctx,
        ownerId,
        ctx.actor.ownerId,
      );
      await notifyIdeaInbox(ctx, {
        kind: "idea_draft",
        actorId: recipientId,
        ideaId: row.id,
        ideaNum: row.num,
        ideaTitle: row.title,
      });
    }
    return { ...row, url: workspaceUrl(ctx, ideaPath(row.num)) };
  },
});

const ideaTextFields = [
  "title",
  "summary",
  "briefForWhom",
  "briefProblem",
  "briefToday",
  "briefSolution",
  "briefWhyNow",
  "notesMd",
] as const;

const ideaUpdate = defineOp({
  name: "idea.update",
  summary: "Edit an idea. Agent edits to approved text become suggestions.",
  kind: "write",
  positional: ["id"],
  input: z.strictObject({
    id: ideaRef,
    title: z
      .string()
      .trim()
      .min(1)
      .max(textLimits.ideaTitle[0])
      .optional()
      .describe("Idea title."),
    summary: shortText.describe("1–2 sentence summary."),
    briefForWhom: shortText.describe("For whom?"),
    briefProblem: shortText.describe("Which problem?"),
    briefToday: shortText.describe("How do they solve it today?"),
    briefSolution: shortText.describe("Our solution in one sentence."),
    briefWhyNow: shortText.describe("Why us, why now?"),
    notesMd: z.string().nullable().optional().describe("Markdown notes."),
    owner: actorRef.nullable().optional().describe("Human owner handle."),
    project: projectRef.nullable().optional().describe("Linked project slug."),
    tags: tagsSchema,
  }),
  async handler(ctx, { id, owner, project, ...fields }) {
    const existing = await getIdea(ctx, id);
    if (fields.title !== undefined) checkText(ctx, "ideaTitle", fields.title);
    for (const key of [
      "summary",
      "briefForWhom",
      "briefProblem",
      "briefToday",
      "briefSolution",
      "briefWhyNow",
    ] as const) {
      if (fields[key] !== undefined) checkText(ctx, "ideaShort", fields[key]);
    }
    if (fields.notesMd !== undefined)
      checkText(ctx, "ideaNotes", fields.notesMd);

    const hasTextChanges = ideaTextFields.some(
      (key) => fields[key] !== undefined && fields[key] !== existing[key],
    );
    const canDirectEditText =
      existing.draft && existing.creatorId === ctx.actor.id;
    if (ctx.actor.kind === "agent" && hasTextChanges && !canDirectEditText) {
      // Apply non-text metadata directly while filing text changes as a suggestion in one audited op.
      const nonTextPatch: Partial<typeof s.idea.$inferInsert> = {};
      const applied: string[] = [];
      if (
        fields.tags !== undefined &&
        JSON.stringify(fields.tags) !== JSON.stringify(existing.tags)
      ) {
        nonTextPatch.tags = fields.tags;
        applied.push("tags");
      }
      if (owner !== undefined) {
        const nextOwnerId =
          owner === null ? null : await resolveOwnerId(ctx, owner);
        if (nextOwnerId !== existing.ownerId) {
          nonTextPatch.ownerId = nextOwnerId;
          applied.push("owner");
        }
      }
      if (project !== undefined) {
        const nextProjectId =
          project === null ? null : (await getProject(ctx, project)).id;
        if (nextProjectId !== existing.projectId) {
          nonTextPatch.projectId = nextProjectId;
          applied.push("project");
        }
      }
      const currentIdea =
        applied.length > 0
          ? await ctx.audit.update("idea", existing, {
              ...nonTextPatch,
              updatedAt: stamp(ctx),
            })
          : existing;

      const patch: s.IdeaPatch = { base: {} };
      const waiting: string[] = [];
      for (const key of ideaTextFields) {
        if (fields[key] !== undefined && fields[key] !== existing[key]) {
          (patch as Record<string, unknown>)[key] = fields[key];
          if (patch.base)
            (patch.base as Record<string, unknown>)[key] = existing[key];
          waiting.push(key);
        }
      }
      const wsLanguage = await resolvedWorkspaceLanguage(ctx.db);
      const comment = await ctx.audit.insert("idea_comment", {
        ideaId: currentIdea.id,
        authorId: ctx.actor.id,
        kind: "suggestion",
        body: t(wsLanguage, "serverPlaybooks.ideaSuggestionBody", {
          fields: waiting.join(", "),
        }),
        patch,
      });
      const recipientId = await resolveHumanRecipient(
        ctx,
        currentIdea.ownerId,
        currentIdea.creatorId,
        ctx.actor.ownerId,
      );
      await notifyIdeaInbox(ctx, {
        kind: "idea_suggestion",
        actorId: recipientId,
        ideaId: currentIdea.id,
        ideaNum: currentIdea.num,
        ideaTitle: currentIdea.title,
        ideaCommentId: comment.id,
      });
      return {
        suggested: true as const,
        applied,
        waiting,
        comment,
        idea: currentIdea,
      };
    }

    const patch: Partial<typeof s.idea.$inferInsert> = {
      updatedAt: stamp(ctx),
    };
    for (const key of ideaTextFields) {
      if (fields[key] !== undefined)
        (patch as Record<string, unknown>)[key] = fields[key];
    }
    if (fields.tags !== undefined) patch.tags = fields.tags;
    if (owner !== undefined)
      patch.ownerId = owner === null ? null : await resolveOwnerId(ctx, owner);
    if (project !== undefined)
      patch.projectId =
        project === null ? null : (await getProject(ctx, project)).id;

    return ctx.audit.update("idea", existing, patch);
  },
});

const ideaStageOp = defineOp({
  name: "idea.stage",
  summary: "Move an active idea. Reopen decided ideas first.",
  kind: "write",
  positional: ["id", "stage"],
  input: z.strictObject({
    id: ideaRef,
    stage: z
      .enum(s.ideaStage.enumValues)
      .describe("Target stage: funke, auswahl or validierung."),
  }),
  async handler(ctx, { id, stage }) {
    const existing = await getIdea(ctx, id);
    if ((decidedStages as readonly string[]).includes(stage)) {
      validation(
        "Use idea.decide to move an idea to bauen, geparkt or verworfen.",
        "Call idea.decide with a decision record.",
      );
    }
    if ((decidedStages as readonly string[]).includes(existing.stage)) {
      conflict(
        `Idea I-${existing.num} is decided.`,
        "Use idea.reopen to move it back to an active stage.",
      );
    }
    if (existing.stage === stage) return existing;
    return ctx.audit.update("idea", existing, {
      stage,
      updatedAt: stamp(ctx),
    });
  },
});

const ideaDecide = defineOp({
  name: "idea.decide",
  summary:
    "Human decision: bauen, geparkt or verworfen. Reason, learning and revisit trigger are optional.",
  kind: "write",
  positional: ["id", "decision"],
  input: z.strictObject({
    id: ideaRef,
    decision: z
      .enum(decidedStages)
      .describe("Decision: bauen, geparkt or verworfen."),
    reason: z
      .enum(s.ideaDecisionReason.enumValues)
      .optional()
      .describe("Optional decision reason."),
    failedAssumption: z
      .string()
      .trim()
      .max(600)
      .nullable()
      .optional()
      .describe("Which assumption failed and the numbers."),
    learning: z
      .string()
      .trim()
      .max(800)
      .nullable()
      .optional()
      .describe("What was learned or can be reused."),
    revisitTrigger: z
      .string()
      .trim()
      .max(400)
      .nullable()
      .optional()
      .describe(
        "Trigger for revisiting a parked idea (wieder ansehen, wenn …).",
      ),
    revisitOn: date
      .nullable()
      .optional()
      .describe("Optional date to revisit a parked idea."),
  }),
  async handler(
    ctx,
    {
      id,
      decision,
      reason,
      failedAssumption,
      learning,
      revisitTrigger,
      revisitOn,
    },
  ) {
    human(ctx);
    const existing = await getIdea(ctx, id);
    const updated = await ctx.audit.update("idea", existing, {
      stage: decision,
      draft: false,
      // Left empty is null, never an empty string that reads like content.
      decisionReason: reason ?? null,
      decisionFailedAssumption: failedAssumption || null,
      decisionLearning: learning || null,
      revisitTrigger: decision === "geparkt" ? revisitTrigger || null : null,
      revisitOn: decision === "geparkt" ? (revisitOn ?? null) : null,
      decidedAt: stamp(ctx),
      decidedBy: ctx.actor.id,
      updatedAt: stamp(ctx),
    });
    await clearIdeaInbox(ctx, {
      kind: "idea_revisit",
      ideaId: existing.id,
      action: `decided:${decision}`,
    });
    if (decision === "geparkt") {
      await resetSweepCycle(ctx, { kind: "idea_revisit", ideaId: existing.id });
    }
    return updated;
  },
});

const ideaReopen = defineOp({
  name: "idea.reopen",
  summary: "Reopen with a reason.",
  kind: "write",
  positional: ["id"],
  input: z.strictObject({
    id: ideaRef,
    stage: z
      .enum(openStages)
      .optional()
      .describe("Stage to reopen into (default auswahl)."),
    reason: z
      .string()
      .trim()
      .max(400)
      .optional()
      .describe("Optional note why it is reopened."),
  }),
  async handler(ctx, { id, stage, reason }) {
    human(ctx);
    const existing = await getIdea(ctx, id);
    const updated = await ctx.audit.update("idea", existing, {
      stage: stage ?? "auswahl",
      archivedAt: null,
      revisitOn: null,
      updatedAt: stamp(ctx),
    });
    if (reason) {
      const wsLanguage = await resolvedWorkspaceLanguage(ctx.db);
      await ctx.audit.insert("idea_comment", {
        ideaId: existing.id,
        authorId: ctx.actor.id,
        kind: "comment",
        body: t(wsLanguage, "serverPlaybooks.ideaReopened", { reason }),
      });
    }
    await clearIdeaInbox(ctx, {
      kind: "idea_revisit",
      ideaId: existing.id,
      action: "reopened",
    });
    return updated;
  },
});

const ideaArchive = defineOp({
  name: "idea.archive",
  summary: "Archive an idea (human only).",
  kind: "destructive",
  positional: ["id"],
  input: z.strictObject({ id: ideaRef }),
  async handler(ctx, { id }) {
    human(ctx);
    const existing = await getIdea(ctx, id);
    if (existing.archivedAt) return existing;
    const updated = await ctx.audit.update("idea", existing, {
      archivedAt: stamp(ctx),
      updatedAt: stamp(ctx),
    });
    await clearIdeaInbox(ctx, {
      kind: "idea_revisit",
      ideaId: existing.id,
      action: "archived",
    });
    await clearIdeaInbox(ctx, {
      kind: "idea_draft",
      ideaId: existing.id,
      action: "archived",
    });
    return updated;
  },
});

const ideaApprove = defineOp({
  name: "idea.approve",
  summary: "Human approval moves a draft to Funke.",
  kind: "write",
  positional: ["id"],
  input: z.strictObject({ id: ideaRef }),
  async handler(ctx, { id }) {
    human(ctx);
    const existing = await getIdea(ctx, id);
    if (!existing.draft) return existing;
    const updated = await ctx.audit.update("idea", existing, {
      draft: false,
      updatedAt: stamp(ctx),
    });
    await clearIdeaInbox(ctx, {
      kind: "idea_draft",
      ideaId: existing.id,
      action: "approved",
    });
    return updated;
  },
});

const ideaReject = defineOp({
  name: "idea.reject",
  summary: "Dismiss a draft (human only).",
  kind: "destructive",
  positional: ["id"],
  input: z.strictObject({ id: ideaRef }),
  async handler(ctx, { id }) {
    human(ctx);
    const existing = await getIdea(ctx, id);
    if (!existing.draft)
      conflict(
        `Idea I-${existing.num} is no longer a draft.`,
        "Use idea.decide to record a decision.",
      );
    const updated = await ctx.audit.update("idea", existing, {
      archivedAt: stamp(ctx),
      updatedAt: stamp(ctx),
    });
    await clearIdeaInbox(ctx, {
      kind: "idea_draft",
      ideaId: existing.id,
      action: "rejected",
    });
    return updated;
  },
});

const ideaVoteOp = defineOp({
  name: "idea.vote",
  summary: "Vote publicly. Use the round action for blind voting.",
  kind: "write",
  positional: ["id"],
  input: z.strictObject({ id: ideaRef }),
  async handler(ctx, { id }) {
    const existing = await getIdea(ctx, id);
    const [current] = await ctx.db
      .select()
      .from(s.ideaVote)
      .where(
        and(
          eq(s.ideaVote.ideaId, existing.id),
          eq(s.ideaVote.actorId, ctx.actor.id),
        ),
      );
    if (!current) {
      await ctx.audit.insert("idea_vote", {
        ideaId: existing.id,
        actorId: ctx.actor.id,
      });
    }
    const [{ total }] = await ctx.db
      .select({ total: count() })
      .from(s.ideaVote)
      .where(eq(s.ideaVote.ideaId, existing.id));
    return { idea: existing.num, voted: true, votes: total };
  },
});

const ideaUnvoteOp = defineOp({
  name: "idea.unvote",
  summary: "Remove your public vote. Preview with dryRun.",
  kind: "destructive",
  positional: ["id"],
  input: z.strictObject({ id: ideaRef, dryRun }),
  async handler(ctx, { id, dryRun }) {
    const existing = await getIdea(ctx, id);
    const [current] = await ctx.db
      .select()
      .from(s.ideaVote)
      .where(
        and(
          eq(s.ideaVote.ideaId, existing.id),
          eq(s.ideaVote.actorId, ctx.actor.id),
        ),
      );
    const plan = new Deletion(ctx, existing.id, dryRun);
    if (current) plan.remove("idea_vote", [current]);
    const [{ total }] = await ctx.db
      .select({ total: count() })
      .from(s.ideaVote)
      .where(eq(s.ideaVote.ideaId, existing.id));
    return {
      ...(await plan.finish("Removed idea vote.")),
      idea: existing.num,
      voted: !!(dryRun && current),
      votes: total - (current && !dryRun ? 1 : 0),
    };
  },
});

const score = z.number().int().min(1).max(5);
const ideaRateOp = defineOp({
  name: "idea.rate",
  summary: "Rate an idea on Wert, Aufwand and Sicherheit (1–5).",
  kind: "write",
  positional: ["id"],
  input: z.strictObject({
    id: ideaRef,
    wert: score.describe("Wert (1–5)."),
    aufwand: score.describe("Aufwand (1–5)."),
    sicherheit: score.describe("Sicherheit (1–5)."),
  }),
  async handler(ctx, { id, wert, aufwand, sicherheit }) {
    const existing = await getIdea(ctx, id);
    const [current] = await ctx.db
      .select()
      .from(s.ideaRating)
      .where(
        and(
          eq(s.ideaRating.ideaId, existing.id),
          eq(s.ideaRating.actorId, ctx.actor.id),
        ),
      );
    if (current) {
      await ctx.audit.update("idea_rating", current, {
        wert,
        aufwand,
        sicherheit,
        updatedAt: stamp(ctx),
      });
    } else {
      await ctx.audit.insert("idea_rating", {
        ideaId: existing.id,
        actorId: ctx.actor.id,
        wert,
        aufwand,
        sicherheit,
        updatedAt: stamp(ctx),
      });
    }
    const ratings = await ctx.db
      .select()
      .from(s.ideaRating)
      .where(eq(s.ideaRating.ideaId, existing.id));
    const avg = (pick: (r: (typeof ratings)[number]) => number) =>
      Math.round(
        (ratings.reduce((sum, r) => sum + pick(r), 0) / ratings.length) * 10,
      ) / 10;
    return {
      idea: existing.num,
      myRating: { wert, aufwand, sicherheit },
      averages: {
        wert: avg((r) => r.wert),
        aufwand: avg((r) => r.aufwand),
        sicherheit: avg((r) => r.sicherheit),
      },
      count: ratings.length,
    };
  },
});

async function resolveUniqueProjectSlug(
  db: Db,
  desiredSlug: string,
  ideaNum: number,
): Promise<string> {
  const isTaken = async (candidate: string) => {
    const [row] = await db
      .select({ id: s.project.id })
      .from(s.project)
      .where(eq(s.project.slug, candidate))
      .limit(1);
    return Boolean(row);
  };
  if (!(await isTaken(desiredSlug))) return slug.parse(desiredSlug);
  for (let attempt = 1; attempt <= 20; attempt++) {
    const suffix = attempt === 1 ? `-i${ideaNum}` : `-i${ideaNum}-${attempt}`;
    const base = desiredSlug
      .slice(0, Math.max(1, 80 - suffix.length))
      .replace(/-+$/g, "");
    const candidate = `${base || `idee`}${suffix}`;
    const parsed = slug.safeParse(candidate);
    if (!parsed.success)
      validation(
        `Could not derive a valid project slug from '${desiredSlug}'.`,
      );
    if (!(await isTaken(parsed.data))) return parsed.data;
  }
  conflict(`Project slug '${desiredSlug}' is already in use.`);
}

const ideaPromote = defineOp({
  name: "idea.promote",
  summary: "Human promotion to project or task. Entering Bauen needs a reason.",
  kind: "write",
  positional: ["id", "to"],
  input: z.strictObject({
    id: ideaRef,
    to: z
      .enum(["project", "task"])
      .describe("Promote target: project or task."),
    project: projectRef
      .optional()
      .describe("Existing project slug to link (when to=project)."),
    slug: slug
      .optional()
      .describe("Slug for the new project (when to=project)."),
    name: z
      .string()
      .trim()
      .min(1)
      .max(120)
      .optional()
      .describe("Name for the new project (when to=project)."),
    tier: z
      .enum(s.tier.enumValues)
      .optional()
      .describe("Tier for the new project (default produkt)."),
    reason: z
      .enum(s.ideaDecisionReason.enumValues)
      .optional()
      .describe(
        "Optional decision reason when promotion creates a bauen decision.",
      ),
    learning: z
      .string()
      .trim()
      .max(800)
      .nullable()
      .optional()
      .describe("Decision note or learning (when to=project)."),
    title: z
      .string()
      .trim()
      .min(1)
      .max(120)
      .optional()
      .describe("Task title (when to=task)."),
    body: z.string().max(800).optional().describe("Task body (when to=task)."),
    assignee: actorRef
      .nullable()
      .optional()
      .describe("Task assignee (when to=task)."),
    weight: z
      .enum(s.weight.enumValues)
      .optional()
      .describe("Task weight (when to=task)."),
  }),
  async handler(ctx, input) {
    human(ctx);
    const existing = await getIdea(ctx, input.id);
    if (input.to === "task") {
      const linkedProject = existing.projectId
        ? (
            await ctx.db
              .select({ slug: s.project.slug })
              .from(s.project)
              .where(eq(s.project.id, existing.projectId))
          )[0]?.slug
        : undefined;
      const wsLanguage = await resolvedWorkspaceLanguage(ctx.db);
      const fromIdea = t(wsLanguage, "serverPlaybooks.ideaPromoteSource", {
        num: existing.num,
      });
      const bodyText =
        input.body ??
        (existing.summary || existing.briefSolution || existing.briefProblem
          ? [
              existing.summary,
              existing.briefSolution
                ? t(wsLanguage, "serverPlaybooks.ideaPromoteSolution", {
                    solution: existing.briefSolution,
                  })
                : null,
              fromIdea,
            ]
              .filter(Boolean)
              .join("\n")
              .slice(0, 800)
          : fromIdea);
      const task = await createTask(ctx, {
        title: (input.title ?? existing.title).slice(0, 120),
        body: bodyText,
        project: linkedProject,
        assignee: input.assignee,
        weight: input.weight ?? "hard",
        ideaId: existing.id,
      });
      return {
        to: "task" as const,
        idea: existing.num,
        task: { ...task, url: workspaceUrl(ctx, `/?t=${task.num}`) },
      };
    }

    // to === "project"
    const enteringBauen = existing.stage !== "bauen";
    const resolvedReason = enteringBauen
      ? (input.reason ?? null)
      : (input.reason ?? existing.decisionReason ?? null);

    // Recognise a completed promotion only via promotedProjectId and an exact target match;
    // refuse conflicting requests with a clear message naming the promoted project.
    if (!existing.promotedProjectId && existing.promotedSlug)
      conflict(
        `This idea was promoted to the deleted project '${existing.promotedSlug}'. Restore the project through history before retrying the promotion.`,
      );
    let targetProject: typeof s.project.$inferSelect;
    if (existing.promotedProjectId) {
      const [promotedProj] = await ctx.db
        .select()
        .from(s.project)
        .where(eq(s.project.id, existing.promotedProjectId));
      const promoted = found(promotedProj, "Project");
      const slugMatches =
        input.slug === undefined ||
        input.slug === promoted.slug ||
        (existing.promotedSlug !== null &&
          input.slug === existing.promotedSlug);
      const mismatched =
        (input.project !== undefined && input.project !== promoted.slug) ||
        !slugMatches ||
        (input.name !== undefined &&
          input.name.slice(0, 120) !== promoted.name) ||
        (input.tier !== undefined && input.tier !== promoted.tier);
      if (mismatched) {
        conflict(
          `Idea I-${existing.num} is already promoted to project '${promoted.slug}' (${promoted.name}).`,
        );
      }
      targetProject = promoted;
    } else if (input.project) {
      targetProject = await getProject(ctx, input.project);
    } else if (existing.projectId && !input.slug && !input.name) {
      const [currentProj] = await ctx.db
        .select()
        .from(s.project)
        .where(eq(s.project.id, existing.projectId));
      targetProject = found(currentProj, "Project");
    } else {
      const desiredSlug =
        input.slug ?? slugifyIdea(existing.title, existing.num);
      const finalSlug = await resolveUniqueProjectSlug(
        ctx.db,
        desiredSlug,
        existing.num,
      );
      const projectTier = input.tier ?? "produkt";
      targetProject = await ctx.audit.insert("project", {
        slug: finalSlug,
        name: (input.name ?? existing.title).slice(0, 120),
        tier: projectTier,
        focus: projectTier === "produkt" ? "produkt" : null,
        statusText: existing.summary
          ? `Gestartet aus Idee I-${existing.num}: ${existing.summary}`.slice(
              0,
              600,
            )
          : `Gestartet aus Idee I-${existing.num}.`,
        statusAt: stamp(ctx),
        statusBy: ctx.actor.id,
      });
    }

    const needsIdeaUpdate =
      existing.stage !== "bauen" ||
      existing.draft ||
      existing.projectId !== targetProject.id ||
      existing.promotedProjectId !== targetProject.id ||
      (input.reason !== undefined &&
        input.reason !== existing.decisionReason) ||
      (input.learning !== undefined &&
        input.learning !== existing.decisionLearning);
    const updatedIdea = needsIdeaUpdate
      ? await ctx.audit.update("idea", existing, {
          stage: "bauen",
          draft: false,
          projectId: targetProject.id,
          promotedProjectId: targetProject.id,
          promotedSlug: existing.promotedProjectId
            ? existing.promotedSlug
            : (input.slug ?? null),
          decisionReason: resolvedReason,
          decisionLearning:
            enteringBauen || input.learning !== undefined
              ? input.learning || null
              : existing.decisionLearning,
          decisionFailedAssumption: enteringBauen
            ? null
            : existing.decisionFailedAssumption,
          revisitTrigger: enteringBauen ? null : existing.revisitTrigger,
          revisitOn: enteringBauen ? null : existing.revisitOn,
          decidedAt: enteringBauen
            ? stamp(ctx)
            : (existing.decidedAt ?? stamp(ctx)),
          decidedBy: enteringBauen
            ? ctx.actor.id
            : (existing.decidedBy ?? ctx.actor.id),
          updatedAt: stamp(ctx),
        })
      : existing;

    // Move open tasks linked to this idea into the target project.
    const openIdeaTasks = await ctx.db
      .select()
      .from(s.task)
      .where(
        and(
          eq(s.task.ideaId, existing.id),
          inArray(s.task.status, [
            "draft",
            "backlog",
            "todo",
            "doing",
            "review",
          ]),
        ),
      );
    let movedTasks = 0;
    for (const task of openIdeaTasks) {
      if (task.projectId === targetProject.id) continue;
      await ctx.audit.update("task", task, {
        projectId: targetProject.id,
        side:
          targetProject.tier === "produkt" ? (task.side ?? "produkt") : null,
        updatedAt: stamp(ctx),
      });
      movedTasks++;
    }

    const timelineTitle = `Aus Idee I-${existing.num} gestartet`;
    const [existingTimeline] = await ctx.db
      .select({ id: s.timelineEntry.id })
      .from(s.timelineEntry)
      .where(
        and(
          eq(s.timelineEntry.projectId, targetProject.id),
          eq(s.timelineEntry.title, timelineTitle),
        ),
      )
      .limit(1);
    if (!existingTimeline) {
      const evidenceRows = await ctx.db
        .select({
          strength: s.evidence.strength,
          verdict: s.evidence.verdict,
        })
        .from(s.evidence)
        .where(eq(s.evidence.ideaId, existing.id));
      const einsatz = evidenceRows.filter(
        (e) => e.strength === "einsatz",
      ).length;
      await ctx.audit.insert("timeline", {
        projectId: targetProject.id,
        at: stamp(ctx),
        kind: "decision",
        level: 1,
        title: timelineTitle,
        body: `${existing.title} · ${evidenceRows.length} Belege (${einsatz} Einsatz)`.slice(
          0,
          400,
        ),
        actorId: ctx.actor.id,
      });
    }
    await clearIdeaInbox(ctx, {
      kind: "idea_revisit",
      ideaId: existing.id,
      action: "promoted",
    });

    return {
      to: "project" as const,
      idea: updatedIdea,
      project: {
        ...targetProject,
        url: workspaceUrl(ctx, `/projekte/${targetProject.slug}`),
      },
      movedTasks,
    };
  },
});

const ideaCommentAdd = defineOp({
  name: "idea.comment.add",
  summary: "Comment on an idea.",
  kind: "write",
  positional: ["id", "text"],
  input: z.strictObject({
    idempotencyKey: idempotencyKey.optional(),
    id: ideaRef,
    text: z.string().trim().min(1).describe(agentCommentRule),
  }),
  async handler(ctx, { id, text }) {
    checkText(ctx, "comment", text);
    const existing = await getIdea(ctx, id);
    return ctx.audit.insert("idea_comment", {
      ideaId: existing.id,
      authorId: ctx.actor.id,
      kind: "comment",
      body: text,
    });
  },
});

function resolveIdeaSuggestion<
  N extends "idea.suggestion.apply" | "idea.suggestion.dismiss",
>(name: N, apply: boolean) {
  return defineOp({
    name,
    summary: apply
      ? "Apply a suggested edit to an idea."
      : "Dismiss a suggested edit to an idea.",
    kind: "write",
    positional: ["id"],
    input: z.strictObject({
      id: recordId.describe("Idea suggestion comment ID."),
    }),
    async handler(ctx, { id }) {
      human(ctx);
      const [row] = await ctx.db
        .select()
        .from(s.ideaComment)
        .where(
          and(eq(s.ideaComment.id, id), eq(s.ideaComment.kind, "suggestion")),
        );
      const suggestion = found(row, "Idea suggestion");
      if (suggestion.resolvedAt)
        conflict(
          `Idea suggestion ${suggestion.id} has already been resolved.`,
          "Read the current idea before proposing another edit.",
        );
      const [target] = await ctx.db
        .select()
        .from(s.idea)
        .where(eq(s.idea.id, suggestion.ideaId));
      const existingIdea = found(target, "Idea");
      if (apply) {
        const patch = suggestion.patch ?? {};
        const base = patch.base ?? {};
        const updates: Partial<typeof s.idea.$inferInsert> = {
          updatedAt: stamp(ctx),
        };
        for (const key of ideaTextFields) {
          if (patch[key] !== undefined) {
            if (base[key] !== undefined && existingIdea[key] !== base[key])
              conflict(
                "The suggested fields changed after this suggestion was filed.",
              );
            (updates as Record<string, unknown>)[key] = patch[key];
          }
        }
        await ctx.audit.update("idea", existingIdea, updates);
      }
      const resolved = await ctx.audit.update("idea_comment", suggestion, {
        resolvedAt: stamp(ctx),
        resolvedBy: ctx.actor.id,
      });
      await clearIdeaInbox(ctx, {
        kind: "idea_suggestion",
        ideaCommentId: id,
        action: apply ? "applied" : "dismissed",
      });
      return resolved;
    },
  });
}

// ---- Blind voting rounds ----

const roundStart = defineOp({
  name: "idea.round.start",
  summary: "Human opens a blind round with a deadline and vote budget.",
  kind: "write",
  input: z.strictObject({
    minutes: z
      .number()
      .int()
      .min(1)
      .max(120)
      .describe("Duration of the round in minutes."),
    votesEach: z
      .number()
      .int()
      .min(1)
      .max(10)
      .describe("Votes each person gets."),
  }),
  async handler(ctx, { minutes, votesEach }) {
    human(ctx);
    const [active] = await ctx.db
      .select()
      .from(s.ideaRound)
      .where(isNull(s.ideaRound.closedAt))
      .limit(1);
    if (active)
      conflict(
        `Voting round ${active.id} is open until ${active.endsAt}.`,
        "Use idea.round.close to reveal its results before starting another round.",
      );
    const endsAt = new Date(ctx.now.getTime() + minutes * 60_000).toISOString();
    return ctx.audit.insert("idea_round", {
      createdBy: ctx.actor.id,
      minutes,
      votesEach,
      endsAt,
    });
  },
});

const roundVote = defineOp({
  name: "idea.round.vote",
  summary: "Vote or retract before the deadline.",
  kind: "write",
  positional: ["idea"],
  input: z.strictObject({
    idea: ideaRef,
    roundId: recordId
      .optional()
      .describe("Round ID (defaults to active round)."),
    remove: z
      .boolean()
      .optional()
      .describe("Set true to retract your vote for this idea."),
    dryRun,
  }),
  async handler(ctx, { idea: ref, roundId, remove, dryRun }) {
    if (dryRun && !remove)
      validation("Preview is available when retracting a vote.");
    const targetIdea = await getIdea(ctx, ref);
    const [round] = await ctx.db
      .select()
      .from(s.ideaRound)
      .where(
        roundId ? eq(s.ideaRound.id, roundId) : isNull(s.ideaRound.closedAt),
      )
      .orderBy(desc(s.ideaRound.createdAt))
      .limit(1);
    const active = found(round, "Active voting round");
    if (active.closedAt)
      conflict(
        `Voting round ${active.id} is closed.`,
        "Use idea.round.status to read results.",
      );
    if (Date.parse(active.endsAt) <= ctx.now.getTime())
      conflict(
        `Voting round ${active.id} expired at ${active.endsAt}.`,
        "Use idea.round.close to reveal its results.",
      );

    const myVotes = await ctx.db
      .select()
      .from(s.ideaRoundVote)
      .where(
        and(
          eq(s.ideaRoundVote.roundId, active.id),
          eq(s.ideaRoundVote.actorId, ctx.actor.id),
        ),
      );
    const existingVote = myVotes.find((v) => v.ideaId === targetIdea.id);
    if (remove) {
      const plan = new Deletion(ctx, active.id, dryRun);
      if (existingVote)
        plan.remove(
          "idea_round_vote",
          [existingVote],
          () => `I-${targetIdea.num}`,
        );
      const result = await plan.finish("Retracted blind vote.");
      return {
        ...result,
        roundId: active.id,
        idea: targetIdea.num,
        voted: false,
        usedVotes: myVotes.length - (existingVote ? 1 : 0),
        votesEach: active.votesEach,
      };
    }
    if (!existingVote) {
      if (myVotes.length >= active.votesEach)
        validation(
          `You already used all ${active.votesEach} votes in this round.`,
        );
      await ctx.audit.insert("idea_round_vote", {
        roundId: active.id,
        ideaId: targetIdea.id,
        actorId: ctx.actor.id,
      });
    }
    return {
      roundId: active.id,
      idea: targetIdea.num,
      voted: true,
      usedVotes: existingVote ? myVotes.length : myVotes.length + 1,
      votesEach: active.votesEach,
    };
  },
});

async function roundResults(db: Db, roundId: string) {
  const rows = await db
    .select({
      ideaId: s.idea.id,
      num: s.idea.num,
      title: s.idea.title,
      stage: s.idea.stage,
      votes: count(s.ideaRoundVote.id),
    })
    .from(s.ideaRoundVote)
    .innerJoin(s.idea, eq(s.idea.id, s.ideaRoundVote.ideaId))
    .where(eq(s.ideaRoundVote.roundId, roundId))
    .groupBy(s.idea.id)
    .orderBy(desc(count(s.ideaRoundVote.id)), asc(s.idea.num));
  return rows;
}

const roundClose = defineOp({
  name: "idea.round.close",
  summary: "Human closes the round and reveals totals.",
  kind: "write",
  input: z.strictObject({
    id: recordId.optional().describe("Round ID (defaults to active round)."),
  }),
  async handler(ctx, { id }) {
    human(ctx);
    const [round] = await ctx.db
      .select()
      .from(s.ideaRound)
      .where(id ? eq(s.ideaRound.id, id) : isNull(s.ideaRound.closedAt))
      .orderBy(desc(s.ideaRound.createdAt))
      .limit(1);
    const active = found(round, "Active voting round");
    if (active.closedAt) {
      return {
        round: active,
        results: await roundResults(ctx.db, active.id),
      };
    }
    const closed = await ctx.audit.update("idea_round", active, {
      closedAt: stamp(ctx),
      closedBy: ctx.actor.id,
    });
    const results = await roundResults(ctx.db, closed.id);
    return { round: closed, results };
  },
});

const roundStatus = defineOp({
  name: "idea.round.status",
  summary: "Read own ballots while open and totals after close.",
  kind: "read",
  input: z.strictObject({
    id: recordId.optional().describe("Optional round ID."),
  }),
  async handler(ctx, { id }) {
    const [round] = await ctx.db
      .select()
      .from(s.ideaRound)
      .where(id ? eq(s.ideaRound.id, id) : undefined)
      .orderBy(desc(s.ideaRound.createdAt))
      .limit(1);
    if (!round) return null;
    if (!round.closedAt) {
      // Blindness: while open, return only the caller's own ballots.
      const ownVotes = await ctx.db
        .select({ ideaNum: s.idea.num })
        .from(s.ideaRoundVote)
        .innerJoin(s.idea, eq(s.idea.id, s.ideaRoundVote.ideaId))
        .where(
          and(
            eq(s.ideaRoundVote.roundId, round.id),
            eq(s.ideaRoundVote.actorId, ctx.actor.id),
          ),
        );
      return {
        ...round,
        myVotes: ownVotes.map((v) => v.ideaNum),
        participants: null as number | null,
        totalVotesCast: null as number | null,
        results: null,
      };
    }
    const allVotes = await ctx.db
      .select({
        ideaId: s.ideaRoundVote.ideaId,
        ideaNum: s.idea.num,
        actorId: s.ideaRoundVote.actorId,
      })
      .from(s.ideaRoundVote)
      .innerJoin(s.idea, eq(s.idea.id, s.ideaRoundVote.ideaId))
      .where(eq(s.ideaRoundVote.roundId, round.id));
    const myVotes = allVotes
      .filter((v) => v.actorId === ctx.actor.id)
      .map((v) => v.ideaNum);
    const participants = new Set(allVotes.map((v) => v.actorId)).size;
    const results = await roundResults(ctx.db, round.id);
    return {
      ...round,
      myVotes,
      participants,
      totalVotesCast: allVotes.length,
      results,
    };
  },
});

// ---- Read models for ideas ----

const ownerActor = alias(s.actor, "idea_owner");
const creatorActor = alias(s.actor, "idea_creator");

const ideaList = defineOp({
  name: "idea.list",
  summary: "Filter idea cards by stage, owner, project or text.",
  kind: "read",
  input: z.strictObject({
    stage: z
      .enum(s.ideaStage.enumValues)
      .optional()
      .describe("Filter by stage."),
    stages: oneOrMany(z.enum(s.ideaStage.enumValues))
      .optional()
      .describe("One stage or a list of stages."),
    owner: actorRef.optional().describe("Filter by owner handle."),
    project: projectRef.optional().describe("Filter by linked project slug."),
    tag: z.string().optional().describe("Filter by tag."),
    query: z.string().trim().max(200).optional().describe("Search text."),
    sort: z
      .enum(["newest", "votes", "wert", "sicherheit", "updated"])
      .optional()
      .describe("Sort order."),
    archived: z.boolean().optional().describe("Include archived ideas."),
    drafts: z.boolean().optional().describe("Include unapproved draft ideas."),
    limit,
  }),
  async handler(ctx, input) {
    const ownerRow = input.owner
      ? await getActor(ctx, input.owner, false)
      : undefined;
    const projectRow = input.project
      ? await getProject(ctx, input.project)
      : undefined;
    const stageList = input.stages ?? (input.stage ? [input.stage] : undefined);
    const query = input.query?.trim();
    const refNum =
      query && /^(?:I-)?\d{1,10}$/i.test(query) ? ideaNo(query) : 0;

    const sort = input.sort ?? "newest";
    const voteCountSql = sql<number>`(select count(*)::int from ${s.ideaVote} where ${s.ideaVote.ideaId} = ${s.idea.id})`;
    const avgWertSql = sql<number>`coalesce((select avg(${s.ideaRating.wert})::float from ${s.ideaRating} where ${s.ideaRating.ideaId} = ${s.idea.id}), 0)`;
    const avgSicherheitSql = sql<number>`coalesce((select avg(${s.ideaRating.sicherheit})::float from ${s.ideaRating} where ${s.ideaRating.ideaId} = ${s.idea.id}), 0)`;
    const einsatzCountSql = sql<number>`(select count(*)::int from ${s.evidence} where ${s.evidence.ideaId} = ${s.idea.id} and ${s.evidence.strength} = 'einsatz')`;
    const orderClauses =
      sort === "votes"
        ? [desc(voteCountSql), desc(s.idea.num)]
        : sort === "wert"
          ? [desc(avgWertSql), desc(voteCountSql), desc(s.idea.num)]
          : sort === "sicherheit"
            ? [desc(avgSicherheitSql), desc(einsatzCountSql), desc(s.idea.num)]
            : sort === "updated"
              ? [desc(s.idea.updatedAt), desc(s.idea.num)]
              : [desc(s.idea.createdAt), desc(s.idea.num)];

    const rows = await ctx.db
      .select({
        id: s.idea.id,
        num: s.idea.num,
        title: s.idea.title,
        summary: s.idea.summary,
        stage: s.idea.stage,
        draft: s.idea.draft,
        owner: ownerActor.handle,
        ownerName: ownerActor.name,
        creator: creatorActor.handle,
        creatorKind: creatorActor.kind,
        project: s.project.slug,
        projectName: s.project.name,
        tags: s.idea.tags,
        decisionReason: s.idea.decisionReason,
        decisionLearning: s.idea.decisionLearning,
        revisitTrigger: s.idea.revisitTrigger,
        revisitOn: s.idea.revisitOn,
        decidedAt: s.idea.decidedAt,
        archivedAt: s.idea.archivedAt,
        createdAt: s.idea.createdAt,
        updatedAt: s.idea.updatedAt,
      })
      .from(s.idea)
      .leftJoin(ownerActor, eq(ownerActor.id, s.idea.ownerId))
      .innerJoin(creatorActor, eq(creatorActor.id, s.idea.creatorId))
      .leftJoin(s.project, eq(s.project.id, s.idea.projectId))
      .where(
        and(
          input.archived ? undefined : isNull(s.idea.archivedAt),
          input.drafts ? undefined : eq(s.idea.draft, false),
          stageList?.length ? inArray(s.idea.stage, stageList) : undefined,
          ownerRow ? eq(s.idea.ownerId, ownerRow.id) : undefined,
          projectRow ? eq(s.idea.projectId, projectRow.id) : undefined,
          input.tag ? sql`${input.tag} = any(${s.idea.tags})` : undefined,
          query
            ? or(
                refNum > 0 ? eq(s.idea.num, refNum) : sql`false`,
                searchLike(s.idea.title, query),
                searchLike(s.idea.summary, query),
                searchLike(s.idea.briefProblem, query),
                searchLike(s.idea.briefSolution, query),
                searchLike(s.idea.briefForWhom, query),
                searchLike(s.idea.notesMd, query),
              )
            : undefined,
        ),
      )
      .orderBy(...orderClauses)
      .limit(input.limit ?? 200);

    if (!rows.length) return [];
    const ids = rows.map((r) => r.id);
    const todayDate = today(ctx);

    const [votes, ratings, evidenceRows, experiments, assumptions] =
      await Promise.all([
        ctx.db
          .select({ ideaId: s.ideaVote.ideaId, actorId: s.ideaVote.actorId })
          .from(s.ideaVote)
          .where(inArray(s.ideaVote.ideaId, ids)),
        ctx.db
          .select()
          .from(s.ideaRating)
          .where(inArray(s.ideaRating.ideaId, ids)),
        ctx.db
          .select({
            ideaId: s.evidence.ideaId,
            strength: s.evidence.strength,
            verdict: s.evidence.verdict,
          })
          .from(s.evidence)
          .where(inArray(s.evidence.ideaId, ids)),
        ctx.db
          .select({
            ideaId: s.experiment.ideaId,
            state: s.experiment.state,
            dueOn: s.experiment.dueOn,
          })
          .from(s.experiment)
          .where(inArray(s.experiment.ideaId, ids)),
        ctx.db
          .select({
            id: s.assumption.id,
            ideaId: s.assumption.ideaId,
            statement: s.assumption.statement,
            kind: s.assumption.kind,
            importance: s.assumption.importance,
            uncertainty: s.assumption.uncertainty,
            state: s.assumption.state,
            createdAt: s.assumption.createdAt,
          })
          .from(s.assumption)
          .where(inArray(s.assumption.ideaId, ids)),
      ]);

    const groupByIdea = <T extends { ideaId: string }>(items: T[]) => {
      const map = new Map<string, T[]>();
      for (const item of items) {
        const list = map.get(item.ideaId);
        if (list) list.push(item);
        else map.set(item.ideaId, [item]);
      }
      return map;
    };
    const votesByIdea = groupByIdea(votes);
    const ratingsByIdea = groupByIdea(ratings);
    const evidenceByIdea = groupByIdea(evidenceRows);
    const experimentsByIdea = groupByIdea(experiments);
    const assumptionsByIdea = groupByIdea(assumptions);

    return rows.map((row) => {
      const v = votesByIdea.get(row.id) ?? [];
      const r = ratingsByIdea.get(row.id) ?? [];
      const e = evidenceByIdea.get(row.id) ?? [];
      const exp = experimentsByIdea.get(row.id) ?? [];
      const a = assumptionsByIdea.get(row.id) ?? [];
      const { riskiestId } = rankAssumptions(a);
      const riskiest = a.find((item) => item.id === riskiestId);
      const myRatingRow = r.find((x) => x.actorId === ctx.actor.id);
      const avg = (pick: (x: (typeof r)[number]) => number) =>
        r.length
          ? Math.round((r.reduce((s, x) => s + pick(x), 0) / r.length) * 10) /
            10
          : null;
      const runningExp = exp.filter((x) => x.state === "laeuft");
      const overdueExp = runningExp.filter(
        (x) => x.dueOn !== null && x.dueOn < todayDate,
      );
      return {
        ...row,
        votes: v.length,
        myVote: v.some((x) => x.actorId === ctx.actor.id),
        avgWert: avg((x) => x.wert),
        avgAufwand: avg((x) => x.aufwand),
        avgSicherheit: avg((x) => x.sicherheit),
        ratingsCount: r.length,
        myRating: myRatingRow
          ? {
              wert: myRatingRow.wert,
              aufwand: myRatingRow.aufwand,
              sicherheit: myRatingRow.sicherheit,
            }
          : null,
        evidence: {
          total: e.length,
          einsatz: e.filter((x) => x.strength === "einsatz").length,
          meinung: e.filter((x) => x.strength === "meinung").length,
          supports: e.filter((x) => x.verdict === "stuetzt").length,
          contradicts: e.filter((x) => x.verdict === "widerspricht").length,
        },
        runningExperiments: runningExp.length,
        overdueExperiments: overdueExp.length,
        riskiestAssumption: riskiest
          ? {
              id: riskiest.id,
              statement: riskiest.statement,
              kind: riskiest.kind,
            }
          : null,
      };
    });
  },
});

const ideaGet = defineOp({
  name: "idea.get",
  summary: "Read the brief, riskiest assumption, evidence and experiments.",
  kind: "read",
  positional: ["id"],
  input: z.strictObject({ id: ideaRef }),
  async handler(ctx, { id }) {
    const base = await getIdea(ctx, id);
    const [
      actors,
      projRows,
      assumptionRows,
      experimentRows,
      evidenceRows,
      voteRows,
      ratingRows,
      commentRows,
      taskRows,
    ] = await Promise.all([
      ctx.db
        .select({
          id: s.actor.id,
          handle: s.actor.handle,
          name: s.actor.name,
          kind: s.actor.kind,
        })
        .from(s.actor),
      base.projectId
        ? ctx.db
            .select({
              id: s.project.id,
              slug: s.project.slug,
              name: s.project.name,
              tier: s.project.tier,
            })
            .from(s.project)
            .where(eq(s.project.id, base.projectId))
        : Promise.resolve([]),
      ctx.db
        .select()
        .from(s.assumption)
        .where(eq(s.assumption.ideaId, base.id))
        .orderBy(asc(s.assumption.createdAt)),
      ctx.db
        .select()
        .from(s.experiment)
        .where(eq(s.experiment.ideaId, base.id))
        .orderBy(desc(s.experiment.createdAt)),
      ctx.db
        .select()
        .from(s.evidence)
        .where(eq(s.evidence.ideaId, base.id))
        .orderBy(desc(s.evidence.occurredOn), desc(s.evidence.createdAt)),
      ctx.db.select().from(s.ideaVote).where(eq(s.ideaVote.ideaId, base.id)),
      ctx.db
        .select()
        .from(s.ideaRating)
        .where(eq(s.ideaRating.ideaId, base.id)),
      ctx.db
        .select()
        .from(s.ideaComment)
        .where(eq(s.ideaComment.ideaId, base.id))
        .orderBy(asc(s.ideaComment.createdAt)),
      ctx.db
        .select({
          id: s.task.id,
          num: s.task.num,
          title: s.task.title,
          status: s.task.status,
          weight: s.task.weight,
          priority: s.task.priority,
          dueOn: s.task.dueOn,
          assigneeId: s.task.assigneeId,
          experimentId: s.task.experimentId,
          projectId: s.task.projectId,
        })
        .from(s.task)
        .where(eq(s.task.ideaId, base.id))
        .orderBy(asc(s.task.num)),
    ]);

    const actorById = new Map(actors.map((a) => [a.id, a]));
    const { items: rankedAssumptions } = rankAssumptions(assumptionRows);
    const assumptionById = new Map(assumptionRows.map((a) => [a.id, a]));
    const experimentById = new Map(experimentRows.map((e) => [e.id, e]));
    const todayDate = today(ctx);

    const avg = (pick: (x: (typeof ratingRows)[number]) => number) =>
      ratingRows.length
        ? Math.round(
            (ratingRows.reduce((acc, x) => acc + pick(x), 0) /
              ratingRows.length) *
              10,
          ) / 10
        : null;
    const myRatingRow = ratingRows.find((r) => r.actorId === ctx.actor.id);

    const evidenceSummary = {
      total: evidenceRows.length,
      einsatz: evidenceRows.filter((e) => e.strength === "einsatz").length,
      meinung: evidenceRows.filter((e) => e.strength === "meinung").length,
      supports: evidenceRows.filter((e) => e.verdict === "stuetzt").length,
      contradicts: evidenceRows.filter((e) => e.verdict === "widerspricht")
        .length,
      einsatzSupports: evidenceRows.filter(
        (e) => e.strength === "einsatz" && e.verdict === "stuetzt",
      ).length,
      einsatzContradicts: evidenceRows.filter(
        (e) => e.strength === "einsatz" && e.verdict === "widerspricht",
      ).length,
    };

    return {
      ...base,
      url: workspaceUrl(ctx, ideaPath(base.num)),
      owner: base.ownerId
        ? (actorById.get(base.ownerId)?.handle ?? null)
        : null,
      creator: actorById.get(base.creatorId)?.handle ?? null,
      creatorKind: actorById.get(base.creatorId)?.kind ?? "human",
      decidedByHandle: base.decidedBy
        ? (actorById.get(base.decidedBy)?.handle ?? null)
        : null,
      project: projRows[0] ?? null,
      assumptions: rankedAssumptions.map((a) => ({
        ...a,
        creator: actorById.get(a.creatorId)?.handle ?? null,
        creatorKind: actorById.get(a.creatorId)?.kind ?? "human",
      })),
      experiments: experimentRows.map((exp) => {
        const expTasks = taskRows.filter((t) => t.experimentId === exp.id);
        const done = expTasks.filter((t) => t.status === "done").length;
        return {
          ...exp,
          owner: exp.ownerId
            ? (actorById.get(exp.ownerId)?.handle ?? null)
            : null,
          creator: actorById.get(exp.creatorId)?.handle ?? null,
          creatorKind: actorById.get(exp.creatorId)?.kind ?? "human",
          thresholdChangedByHandle: exp.thresholdChangedBy
            ? (actorById.get(exp.thresholdChangedBy)?.handle ?? null)
            : null,
          tasksTotal: expTasks.length,
          tasksDone: done,
          isOverdue:
            exp.state === "laeuft" &&
            exp.dueOn !== null &&
            exp.dueOn < todayDate,
          tasks: expTasks.map((t) => ({
            ...t,
            assignee: t.assigneeId
              ? (actorById.get(t.assigneeId)?.handle ?? null)
              : null,
            assigneeKind: t.assigneeId
              ? (actorById.get(t.assigneeId)?.kind ?? null)
              : null,
          })),
        };
      }),
      evidence: evidenceRows.map((ev) => ({
        ...ev,
        creator: actorById.get(ev.creatorId)?.handle ?? null,
        creatorKind: actorById.get(ev.creatorId)?.kind ?? "human",
        assumptionStatement: ev.assumptionId
          ? (assumptionById.get(ev.assumptionId)?.statement ?? null)
          : null,
        experimentTitle: ev.experimentId
          ? (experimentById.get(ev.experimentId)?.title ?? null)
          : null,
      })),
      evidenceSummary,
      votes: {
        count: voteRows.length,
        myVote: voteRows.some((v) => v.actorId === ctx.actor.id),
        voters: voteRows
          .map((v) => actorById.get(v.actorId)?.handle)
          .filter((h): h is string => Boolean(h)),
      },
      ratings: {
        count: ratingRows.length,
        averages: {
          wert: avg((r) => r.wert),
          aufwand: avg((r) => r.aufwand),
          sicherheit: avg((r) => r.sicherheit),
        },
        myRating: myRatingRow
          ? {
              wert: myRatingRow.wert,
              aufwand: myRatingRow.aufwand,
              sicherheit: myRatingRow.sicherheit,
            }
          : null,
        entries: ratingRows.map((r) => ({
          actor: actorById.get(r.actorId)?.handle ?? null,
          wert: r.wert,
          aufwand: r.aufwand,
          sicherheit: r.sicherheit,
        })),
      },
      tasks: taskRows.map((t) => ({
        ...t,
        assignee: t.assigneeId
          ? (actorById.get(t.assigneeId)?.handle ?? null)
          : null,
        assigneeKind: t.assigneeId
          ? (actorById.get(t.assigneeId)?.kind ?? null)
          : null,
      })),
      comments: commentRows.map((c) => ({
        ...c,
        author: actorById.get(c.authorId)?.handle ?? null,
        authorKind: actorById.get(c.authorId)?.kind ?? "human",
      })),
      suggestedNextStep: suggestedNextStepFor(
        assumptionRows,
        experimentRows,
        evidenceRows,
      ),
      prototypeWarning: shouldWarnPrototype(assumptionRows, evidenceRows),
    };
  },
});

// ---- Assumptions ----

const assumptionAdd = defineOp({
  name: "assumption.add",
  summary: "Record what must be true. Flag importance and uncertainty.",
  kind: "write",
  positional: ["idea", "statement"],
  input: z.strictObject({
    idea: ideaRef,
    statement: z
      .string()
      .trim()
      .min(1)
      .max(400)
      .describe("Statement that must be true."),
    kind: z
      .enum(s.assumptionKind.enumValues)
      .describe("Kind: wollen, zahlen or bauen."),
    importance: z
      .enum(s.assumptionLevel.enumValues)
      .optional()
      .describe("Wichtigkeit: hoch or niedrig (default hoch)."),
    uncertainty: z
      .enum(s.assumptionLevel.enumValues)
      .optional()
      .describe("Unsicherheit: hoch or niedrig (default hoch)."),
  }),
  async handler(ctx, { idea: ref, statement, kind, importance, uncertainty }) {
    checkText(ctx, "ideaShort", statement);
    const existing = await getIdea(ctx, ref);
    const row = await ctx.audit.insert("assumption", {
      ideaId: existing.id,
      statement,
      kind,
      importance: importance ?? "hoch",
      uncertainty: uncertainty ?? "hoch",
      state: "offen",
      creatorId: ctx.actor.id,
      updatedAt: stamp(ctx),
    });
    return {
      ...row,
      url: workspaceUrl(ctx, ideaPath(existing.num, `assumption-${row.id}`)),
    };
  },
});

const assumptionUpdate = defineOp({
  name: "assumption.update",
  summary: "Edit an assumption. Human text is protected from agent edits.",
  kind: "write",
  positional: ["id"],
  input: z.strictObject({
    id: recordId.describe("Assumption ID."),
    statement: z.string().trim().min(1).max(400).optional(),
    kind: z.enum(s.assumptionKind.enumValues).optional(),
    importance: z.enum(s.assumptionLevel.enumValues).optional(),
    uncertainty: z.enum(s.assumptionLevel.enumValues).optional(),
    state: z
      .enum(s.assumptionState.enumValues)
      .optional()
      .describe(
        "Assumption state: offen, wird_geprueft, bestaetigt or widerlegt.",
      ),
  }),
  async handler(ctx, { id, ...fields }) {
    const [row] = await ctx.db
      .select()
      .from(s.assumption)
      .where(eq(s.assumption.id, id));
    const existing = found(row, "Assumption");
    if (fields.statement !== undefined) {
      checkText(ctx, "ideaShort", fields.statement);
      if (
        ctx.actor.kind === "agent" &&
        existing.creatorId !== ctx.actor.id &&
        fields.statement !== existing.statement
      ) {
        forbidden("Agents cannot overwrite a human-written assumption.");
      }
    }
    return ctx.audit.update("assumption", existing, {
      ...fields,
      updatedAt: stamp(ctx),
    });
  },
});

const assumptionRemove = defineOp({
  name: "assumption.remove",
  summary: "Remove an assumption. Agents can remove their own.",
  kind: "destructive",
  positional: ["id"],
  input: z.strictObject({ id: recordId.describe("Assumption ID."), dryRun }),
  async handler(ctx, { id, dryRun }) {
    const [row] = await ctx.db
      .select()
      .from(s.assumption)
      .where(eq(s.assumption.id, id));
    const existing = found(row, "Assumption");
    if (ctx.actor.kind === "agent" && existing.creatorId !== ctx.actor.id)
      forbidden("Agents may only remove assumptions they created.");
    const linkedEvidence = await ctx.db
      .select()
      .from(s.evidence)
      .where(eq(s.evidence.assumptionId, existing.id));
    const experiments = await ctx.db.query.experiment.findMany({
      where: sql`${id}::uuid = any(${s.experiment.assumptionIds})`,
    });
    const plan = new Deletion(ctx, id, dryRun);
    plan.add(
      "moved",
      "evidence detached from assumption",
      linkedEvidence.map(({ id }) => id),
      async () => {
        for (const ev of linkedEvidence)
          await ctx.audit.update("evidence", ev, { assumptionId: null });
      },
    );
    plan.add(
      "moved",
      "experiments detached from assumption",
      experiments.map(({ id }) => id),
      async () => {
        for (const experiment of experiments)
          await ctx.audit.update("experiment", experiment, {
            assumptionIds: experiment.assumptionIds.filter((ref) => ref !== id),
          });
      },
    );
    plan.remove("assumption", [existing]);
    return {
      ...(await plan.finish("Removed assumption.", {
        entity: "assumption",
        id,
      })),
      removed: !dryRun,
    };
  },
});

// ---- Experiments ----

async function activateExperiment(
  ctx: RunContext,
  exp: Experiment,
  ideaRow: Idea,
  pb: Playbook | null,
  overrideWarning?: boolean,
) {
  if (exp.state === "laeuft")
    return {
      experiment: {
        ...exp,
        url: workspaceUrl(ctx, ideaPath(ideaRow.num, `experiment-${exp.id}`)),
      },
      tasks: [] as (typeof s.task.$inferSelect)[],
    };
  if (exp.state === "beendet")
    conflict(
      `Experiment ${exp.id} is concluded.`,
      "Start a new experiment to run another test.",
    );

  const [assumptionRows, evidenceRows] = await Promise.all([
    ctx.db
      .select()
      .from(s.assumption)
      .where(eq(s.assumption.ideaId, ideaRow.id)),
    ctx.db
      .select({
        assumptionId: s.evidence.assumptionId,
        verdict: s.evidence.verdict,
      })
      .from(s.evidence)
      .where(eq(s.evidence.ideaId, ideaRow.id)),
  ]);

  if (
    pb?.slug === "prototyp-48h" &&
    !overrideWarning &&
    shouldWarnPrototype(assumptionRows, evidenceRows)
  ) {
    conflict(t("en", "serverPlaybooks.prototypeDemandWarning"));
  }

  const dueOn =
    exp.dueOn ??
    daysAfter(new Date(today(ctx)), pb?.typicalDurationDays ?? 7)
      .toISOString()
      .slice(0, 10);

  const started = await ctx.audit.update("experiment", exp, {
    state: "laeuft",
    startedAt: stamp(ctx),
    dueOn,
    initialThreshold: exp.threshold,
    updatedAt: stamp(ctx),
  });

  // Move linked open assumptions to wird_geprueft.
  for (const assumptionId of exp.assumptionIds) {
    const target = assumptionRows.find((a) => a.id === assumptionId);
    if (target && target.state === "offen") {
      await ctx.audit.update("assumption", target, {
        state: "wird_geprueft",
        updatedAt: stamp(ctx),
      });
    }
  }

  // Advance funke / auswahl ideas to validierung automatically when an experiment starts.
  if (ideaRow.stage === "funke" || ideaRow.stage === "auswahl") {
    await ctx.audit.update("idea", ideaRow, {
      stage: "validierung",
      updatedAt: stamp(ctx),
    });
  }

  // Generate real Zack tasks from playbook steps (state transition above prevents double generation).
  const wsLanguage = await resolvedWorkspaceLanguage(ctx.db);
  const resolvedPb = pb ? resolvePlaybookForLanguage(pb, wsLanguage) : null;
  const createdTasks: (typeof s.task.$inferSelect)[] = [];
  if (resolvedPb && resolvedPb.steps.length > 0) {
    const ownerId = exp.ownerId ?? ideaRow.ownerId ?? ctx.actor.id;
    const [ownerRow] = ownerId
      ? await ctx.db
          .select({ handle: s.actor.handle, kind: s.actor.kind })
          .from(s.actor)
          .where(eq(s.actor.id, ownerId))
      : [];
    const ownerHandle = ownerRow?.kind === "human" ? ownerRow.handle : null;
    const agentHandle = await resolveDefaultAgentHandle(ctx, ownerId);
    const linkedProject = ideaRow.projectId
      ? (
          await ctx.db
            .select({ slug: s.project.slug })
            .from(s.project)
            .where(eq(s.project.id, ideaRow.projectId))
        )[0]?.slug
      : undefined;

    for (const step of resolvedPb.steps) {
      const assignee =
        step.defaultAssignee === "owner"
          ? ownerHandle
          : step.defaultAssignee === "agent"
            ? step.weight === "hard"
              ? ownerHandle
              : agentHandle
            : null;
      const stepDue = daysAfter(new Date(today(ctx)), step.dayOffset)
        .toISOString()
        .slice(0, 10);
      const task = await createTask(ctx, {
        title: step.title,
        body: step.body ?? null,
        fromPlaybook: true,
        weight: step.weight,
        assignee,
        project: linkedProject,
        dueOn: stepDue,
        ideaId: ideaRow.id,
        experimentId: exp.id,
        confirmed: ctx.actor.kind === "agent" ? false : undefined,
      });
      createdTasks.push(task);
    }
  }

  return {
    experiment: {
      ...started,
      url: workspaceUrl(ctx, ideaPath(ideaRow.num, `experiment-${started.id}`)),
    },
    tasks: createdTasks,
  };
}

async function assertIdeaAssumptions(
  db: Db,
  ideaId: string,
  assumptionIds: readonly string[],
): Promise<string[]> {
  const unique = [...new Set(assumptionIds)];
  if (unique.length === 0) return unique;
  const valid = await db
    .select({ id: s.assumption.id })
    .from(s.assumption)
    .where(
      and(eq(s.assumption.ideaId, ideaId), inArray(s.assumption.id, unique)),
    );
  if (valid.length !== unique.length)
    validation("All assumptions must belong to this idea.");
  return unique;
}

const experimentCreate = defineOp({
  name: "experiment.create",
  summary: "Draft an experiment from a playbook or explicit test criteria.",
  kind: "write",
  positional: ["idea", "playbook"],
  input: z.strictObject({
    idea: ideaRef,
    playbook: slug
      .optional()
      .describe("Playbook slug to base this experiment on."),
    title: z
      .string()
      .trim()
      .min(1)
      .max(140)
      .optional()
      .describe("Experiment title (defaults to playbook name)."),
    hypothesis: z
      .string()
      .trim()
      .min(1)
      .max(600)
      .optional()
      .describe("Hypothesis (e.g. 'Mindestens X % von Y tun Z')."),
    metric: z
      .string()
      .trim()
      .min(1)
      .max(300)
      .optional()
      .describe("What number or observation is measured."),
    threshold: z
      .string()
      .trim()
      .min(1)
      .max(300)
      .optional()
      .describe("Success threshold agreed before start."),
    dueOn: date.optional(),
    assumptions: oneOrMany(recordId)
      .optional()
      .describe("Assumption UUID or UUIDs."),
    owner: actorRef.nullable().optional(),
    startNow: z
      .boolean()
      .optional()
      .describe("Start immediately and generate tasks."),
    overrideWarning: z
      .boolean()
      .optional()
      .describe("Override the Prototyp-48h demand warning."),
  }),
  async handler(ctx, input) {
    const ideaRow = await getIdea(ctx, input.idea);
    const pb = input.playbook ? await getPlaybook(ctx, input.playbook) : null;
    const wsLanguage = await resolvedWorkspaceLanguage(ctx.db);
    const title = pb
      ? resolveBuiltInExperimentField(pb, "name", input.title, wsLanguage)
      : input.title;
    const hypothesis = pb
      ? resolveBuiltInExperimentField(
          pb,
          "hypothesisTemplate",
          input.hypothesis,
          wsLanguage,
        )
      : input.hypothesis;
    const metric = pb
      ? resolveBuiltInExperimentField(pb, "metric", input.metric, wsLanguage)
      : input.metric;
    const threshold = pb
      ? resolveBuiltInExperimentField(
          pb,
          "defaultThreshold",
          input.threshold,
          wsLanguage,
        )
      : input.threshold;
    if (!title || !hypothesis || !metric || !threshold) {
      validation(
        "Provide a playbook or specify title, hypothesis, metric and threshold.",
      );
    }
    const ownerId =
      input.owner !== undefined
        ? await resolveOwnerId(ctx, input.owner)
        : (ideaRow.ownerId ??
          (ctx.actor.kind === "human" ? ctx.actor.id : ctx.actor.ownerId));
    const assumptionIds = await assertIdeaAssumptions(
      ctx.db,
      ideaRow.id,
      input.assumptions ?? [],
    );
    const created = await ctx.audit.insert("experiment", {
      ideaId: ideaRow.id,
      playbookId: pb?.id ?? null,
      playbookSlug: pb?.slug ?? null,
      title,
      hypothesis,
      metric,
      threshold,
      assumptionIds,
      state: "entwurf",
      dueOn: input.dueOn ?? null,
      ownerId: ownerId ?? null,
      creatorId: ctx.actor.id,
      updatedAt: stamp(ctx),
    });
    if (input.startNow) {
      return activateExperiment(
        ctx,
        created,
        ideaRow,
        pb,
        input.overrideWarning,
      );
    }
    return {
      experiment: {
        ...created,
        url: workspaceUrl(
          ctx,
          ideaPath(ideaRow.num, `experiment-${created.id}`),
        ),
      },
      tasks: [],
    };
  },
});

const experimentUpdate = defineOp({
  name: "experiment.update",
  summary:
    "Edit a draft or running test. Running threshold changes are logged.",
  kind: "write",
  positional: ["id"],
  input: z.strictObject({
    id: recordId.describe("Experiment ID."),
    title: z.string().trim().min(1).max(140).optional(),
    hypothesis: z.string().trim().min(1).max(600).optional(),
    metric: z.string().trim().min(1).max(300).optional(),
    threshold: z.string().trim().min(1).max(300).optional(),
    thresholdChangeReason: z
      .string()
      .trim()
      .max(300)
      .optional()
      .describe("Reason when changing threshold after start."),
    dueOn: date.nullable().optional(),
    assumptions: oneOrMany(recordId).optional(),
    owner: actorRef.nullable().optional(),
  }),
  async handler(
    ctx,
    { id, thresholdChangeReason, assumptions, owner, ...fields },
  ) {
    const [row] = await ctx.db
      .select()
      .from(s.experiment)
      .where(eq(s.experiment.id, id));
    const existing = found(row, "Experiment");
    if (existing.state === "beendet")
      conflict(
        `Experiment ${existing.id} is concluded.`,
        "Create a separate experiment for the next test.",
      );
    const updates: Partial<typeof s.experiment.$inferInsert> = {
      ...fields,
      updatedAt: stamp(ctx),
    };
    if (assumptions !== undefined) {
      updates.assumptionIds = await assertIdeaAssumptions(
        ctx.db,
        existing.ideaId,
        assumptions,
      );
    }
    if (owner !== undefined) updates.ownerId = await resolveOwnerId(ctx, owner);
    if (
      fields.threshold !== undefined &&
      fields.threshold !== existing.threshold &&
      existing.state === "laeuft"
    ) {
      updates.thresholdChangedAt = stamp(ctx);
      updates.thresholdChangedBy = ctx.actor.id;
      updates.thresholdChangeReason =
        thresholdChangeReason ??
        t(
          await resolvedWorkspaceLanguage(ctx.db),
          "serverPlaybooks.thresholdChangedDefault",
        );
    }
    const updated = await ctx.audit.update("experiment", existing, updates);
    if (fields.dueOn !== undefined && fields.dueOn !== existing.dueOn) {
      await resetSweepCycle(ctx, {
        kind: "experiment_due",
        experimentId: existing.id,
      });
    }
    return updated;
  },
});

const experimentTarget = z
  .union([
    z.number().int().positive().max(2147483647),
    z.string().regex(/^(?:I-)?\d{1,10}$/i),
    z.uuid(),
  ])
  .describe("Experiment UUID, or an idea number (e.g. I-12) with a playbook.");

const experimentStart = defineOp({
  name: "experiment.start",
  summary: "Start a test and set its deadline. Playbooks generate tasks.",
  kind: "write",
  positional: ["id", "playbook"],
  input: z.strictObject({
    id: experimentTarget,
    playbook: slug
      .optional()
      .describe(
        "Playbook slug when starting directly on an idea (e.g. I-12 landingpage-test).",
      ),
    title: z.string().trim().min(1).max(140).optional(),
    hypothesis: z.string().trim().min(1).max(600).optional(),
    metric: z.string().trim().min(1).max(300).optional(),
    threshold: z.string().trim().min(1).max(300).optional(),
    dueOn: date.optional(),
    assumptions: oneOrMany(recordId).optional(),
    owner: actorRef.nullable().optional(),
    overrideWarning: z.boolean().optional(),
  }),
  async handler(ctx, input) {
    const isUuid =
      typeof input.id === "string" &&
      /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(
        input.id,
      );
    if (isUuid) {
      const [row] = await ctx.db
        .select()
        .from(s.experiment)
        .where(eq(s.experiment.id, input.id as string));
      const exp = found(row, "Experiment");
      const [ideaRow] = await ctx.db
        .select()
        .from(s.idea)
        .where(eq(s.idea.id, exp.ideaId));
      const pb = exp.playbookId
        ? ((
            await ctx.db
              .select()
              .from(s.playbook)
              .where(eq(s.playbook.id, exp.playbookId))
          )[0] ?? null)
        : null;
      return activateExperiment(
        ctx,
        exp,
        found(ideaRow, "Idea"),
        pb,
        input.overrideWarning,
      );
    }

    // Starting directly on an idea with a playbook: zack experiment start I-12 landingpage-test
    const ideaRow = await getIdea(ctx, input.id as string | number);
    const pb = input.playbook ? await getPlaybook(ctx, input.playbook) : null;
    if (
      !pb &&
      (!input.title || !input.hypothesis || !input.metric || !input.threshold)
    ) {
      validation(
        "Pass a playbook slug (e.g. landingpage-test) or title, hypothesis, metric and threshold.",
      );
    }
    const ownerId =
      input.owner !== undefined
        ? await resolveOwnerId(ctx, input.owner)
        : (ideaRow.ownerId ??
          (ctx.actor.kind === "human" ? ctx.actor.id : ctx.actor.ownerId));
    let assumptionIds = await assertIdeaAssumptions(
      ctx.db,
      ideaRow.id,
      input.assumptions ?? [],
    );
    if (assumptionIds.length === 0) {
      const openAssumptions = await ctx.db
        .select()
        .from(s.assumption)
        .where(eq(s.assumption.ideaId, ideaRow.id));
      const { riskiestId } = rankAssumptions(openAssumptions);
      if (riskiestId) assumptionIds = [riskiestId];
    }
    const wsLanguage = await resolvedWorkspaceLanguage(ctx.db);
    const created = await ctx.audit.insert("experiment", {
      ideaId: ideaRow.id,
      playbookId: pb?.id ?? null,
      playbookSlug: pb?.slug ?? null,
      title: pb
        ? resolveBuiltInExperimentField(pb, "name", input.title, wsLanguage)
        : (input.title ??
          t(wsLanguage, "serverPlaybooks.defaultExperimentTitle")),
      hypothesis: pb
        ? resolveBuiltInExperimentField(
            pb,
            "hypothesisTemplate",
            input.hypothesis,
            wsLanguage,
          )
        : (input.hypothesis ?? ""),
      metric: pb
        ? resolveBuiltInExperimentField(pb, "metric", input.metric, wsLanguage)
        : (input.metric ?? ""),
      threshold: pb
        ? resolveBuiltInExperimentField(
            pb,
            "defaultThreshold",
            input.threshold,
            wsLanguage,
          )
        : (input.threshold ?? ""),
      assumptionIds,
      state: "entwurf",
      dueOn: input.dueOn ?? null,
      ownerId: ownerId ?? null,
      creatorId: ctx.actor.id,
      updatedAt: stamp(ctx),
    });
    return activateExperiment(ctx, created, ideaRow, pb, input.overrideWarning);
  },
});

const experimentConclude = defineOp({
  name: "experiment.conclude",
  summary: "Close a running experiment with result, outcome and learning.",
  kind: "write",
  positional: ["id"],
  input: z.strictObject({
    id: recordId.describe("Experiment ID."),
    result: z
      .string()
      .trim()
      .min(1)
      .max(300)
      .describe("Observed result number or summary."),
    outcome: z
      .enum(s.experimentOutcome.enumValues)
      .describe("Outcome: bestanden, durchgefallen or unklar."),
    learning: z
      .string()
      .trim()
      .min(1)
      .max(600)
      .describe("One sentence of what was learned."),
    updateAssumptions: z
      .boolean()
      .optional()
      .describe("Update linked assumptions from outcome (default true)."),
  }),
  async handler(ctx, { id, result, outcome, learning, updateAssumptions }) {
    checkText(ctx, "ideaShort", learning);
    const [row] = await ctx.db
      .select()
      .from(s.experiment)
      .where(eq(s.experiment.id, id));
    const existing = found(row, "Experiment");
    if (existing.state === "beendet")
      conflict(
        `Experiment ${existing.id} is already concluded.`,
        "Read the recorded result with idea.get.",
      );
    if (existing.state !== "laeuft")
      conflict(
        `Experiment ${existing.id} is still a draft.`,
        "Use experiment.start before concluding it.",
      );
    const concluded = await ctx.audit.update("experiment", existing, {
      state: "beendet",
      concludedAt: stamp(ctx),
      result,
      outcome,
      learning,
      updatedAt: stamp(ctx),
    });
    if (updateAssumptions !== false && existing.assumptionIds.length > 0) {
      const linked = await ctx.db
        .select()
        .from(s.assumption)
        .where(
          and(
            eq(s.assumption.ideaId, existing.ideaId),
            inArray(s.assumption.id, existing.assumptionIds),
          ),
        );
      const nextState: Assumption["state"] =
        outcome === "bestanden"
          ? "bestaetigt"
          : outcome === "durchgefallen"
            ? "widerlegt"
            : "offen";
      for (const item of linked) {
        if (item.state === "wird_geprueft" || item.state === "offen") {
          await ctx.audit.update("assumption", item, {
            state: nextState,
            updatedAt: stamp(ctx),
          });
        }
      }
    }
    await clearIdeaInbox(ctx, {
      kind: "experiment_due",
      experimentId: existing.id,
      action: `concluded:${outcome}`,
    });
    return concluded;
  },
});

const experimentList = defineOp({
  name: "experiment.list",
  summary: "Filter experiments by state or deadline.",
  kind: "read",
  input: z.strictObject({
    idea: ideaRef.optional(),
    state: z
      .enum(s.experimentState.enumValues)
      .optional()
      .describe("Experiment state: entwurf, laeuft or beendet."),
    due: z
      .enum(["overdue", "soon", "all"])
      .optional()
      .describe("Filter by due date (overdue, soon within 3 days, or all)."),
    owner: actorRef.optional(),
    limit,
  }),
  async handler(ctx, { idea: ref, state, due, owner, limit }) {
    const ideaRow = ref ? await getIdea(ctx, ref) : undefined;
    const ownerRow = owner ? await getActor(ctx, owner, false) : undefined;
    const todayDate = today(ctx);
    const soonDate = daysAfter(new Date(todayDate), 3)
      .toISOString()
      .slice(0, 10);

    const rows = await ctx.db
      .select({
        id: s.experiment.id,
        ideaId: s.experiment.ideaId,
        ideaNum: s.idea.num,
        ideaTitle: s.idea.title,
        ideaStage: s.idea.stage,
        playbookSlug: s.experiment.playbookSlug,
        title: s.experiment.title,
        hypothesis: s.experiment.hypothesis,
        metric: s.experiment.metric,
        threshold: s.experiment.threshold,
        initialThreshold: s.experiment.initialThreshold,
        thresholdChangedAt: s.experiment.thresholdChangedAt,
        thresholdChangeReason: s.experiment.thresholdChangeReason,
        state: s.experiment.state,
        startedAt: s.experiment.startedAt,
        dueOn: s.experiment.dueOn,
        concludedAt: s.experiment.concludedAt,
        result: s.experiment.result,
        outcome: s.experiment.outcome,
        learning: s.experiment.learning,
        owner: ownerActor.handle,
        creator: creatorActor.handle,
        creatorKind: creatorActor.kind,
        createdAt: s.experiment.createdAt,
      })
      .from(s.experiment)
      .innerJoin(s.idea, eq(s.idea.id, s.experiment.ideaId))
      .leftJoin(ownerActor, eq(ownerActor.id, s.experiment.ownerId))
      .innerJoin(creatorActor, eq(creatorActor.id, s.experiment.creatorId))
      .where(
        and(
          ideaRow ? eq(s.experiment.ideaId, ideaRow.id) : undefined,
          state ? eq(s.experiment.state, state) : undefined,
          ownerRow ? eq(s.experiment.ownerId, ownerRow.id) : undefined,
          due === "overdue"
            ? and(
                eq(s.experiment.state, "laeuft"),
                lte(s.experiment.dueOn, todayDate),
              )
            : due === "soon"
              ? and(
                  eq(s.experiment.state, "laeuft"),
                  lte(s.experiment.dueOn, soonDate),
                )
              : undefined,
        ),
      )
      .orderBy(
        sql`case ${s.experiment.state} when 'laeuft' then 0 when 'entwurf' then 1 else 2 end`,
        asc(s.experiment.dueOn),
        desc(s.experiment.createdAt),
      )
      .limit(limit ?? 100);

    if (!rows.length) return [];
    const expIds = rows.map((r) => r.id);
    const tasks = await ctx.db
      .select({
        experimentId: s.task.experimentId,
        status: s.task.status,
      })
      .from(s.task)
      .where(inArray(s.task.experimentId, expIds));

    const todayMs = new Date(`${todayDate}T00:00:00Z`).getTime();
    return rows.map((row) => {
      const expTasks = tasks.filter((t) => t.experimentId === row.id);
      const daysLeft = row.dueOn
        ? Math.round(
            (new Date(`${row.dueOn}T00:00:00Z`).getTime() - todayMs) /
              86_400_000,
          )
        : null;
      return {
        ...row,
        tasksTotal: expTasks.length,
        tasksDone: expTasks.filter((t) => t.status === "done").length,
        daysLeft,
        isOverdue: row.state === "laeuft" && daysLeft !== null && daysLeft < 0,
      };
    });
  },
});

// ---- Evidence (Belege) ----

const evidenceAdd = defineOp({
  name: "evidence.add",
  summary: "Record Meinung or Einsatz against an idea or test.",
  kind: "write",
  positional: ["idea", "text"],
  input: z.strictObject({
    idea: ideaRef,
    kind: z
      .enum(s.evidenceKind.enumValues)
      .describe(
        "Kind: gespraech, zahl, zusage, wettbewerber, demo or sonstiges.",
      ),
    text: z
      .string()
      .trim()
      .min(1)
      .max(1200)
      .describe("Observation text or finding."),
    verdict: z
      .enum(s.evidenceVerdict.enumValues)
      .describe("Verdict: stuetzt, widerspricht or neutral."),
    strength: z
      .enum(s.evidenceStrength.enumValues)
      .describe("Strength: meinung (opinion) or einsatz (real commitment)."),
    experiment: recordId.nullable().optional(),
    assumption: recordId.nullable().optional(),
    value: z
      .string()
      .trim()
      .max(120)
      .nullable()
      .optional()
      .describe("Optional numeric metric or monetary figure (e.g. '6,8 %')."),
    link: z
      .string()
      .trim()
      .max(500)
      .nullable()
      .optional()
      .describe("Optional source URL or reference."),
    fileId: recordId.nullable().optional(),
    occurredOn: date
      .optional()
      .describe("Date of observation (defaults to today)."),
    sourceLabel: z
      .string()
      .trim()
      .max(200)
      .nullable()
      .optional()
      .describe("Who or where this came from."),
  }),
  async handler(ctx, input) {
    const ideaRow = await getIdea(ctx, input.idea);
    if (input.experiment) {
      const [exp] = await ctx.db
        .select({ id: s.experiment.id, ideaId: s.experiment.ideaId })
        .from(s.experiment)
        .where(eq(s.experiment.id, input.experiment));
      const foundExp = found(exp, "Experiment");
      if (foundExp.ideaId !== ideaRow.id)
        validation("Experiment does not belong to this idea.");
    }
    if (input.assumption) {
      const [assump] = await ctx.db
        .select({ id: s.assumption.id, ideaId: s.assumption.ideaId })
        .from(s.assumption)
        .where(eq(s.assumption.id, input.assumption));
      const foundAssump = found(assump, "Assumption");
      if (foundAssump.ideaId !== ideaRow.id)
        validation("Assumption does not belong to this idea.");
    }
    const row = await ctx.audit.insert("evidence", {
      ideaId: ideaRow.id,
      experimentId: input.experiment ?? null,
      assumptionId: input.assumption ?? null,
      kind: input.kind,
      text: input.text,
      value: input.value ?? null,
      link: input.link ?? null,
      fileId: input.fileId ?? null,
      occurredOn: input.occurredOn ?? today(ctx),
      sourceLabel: input.sourceLabel ?? null,
      verdict: input.verdict,
      strength: input.strength,
      creatorId: ctx.actor.id,
      updatedAt: stamp(ctx),
    });
    return {
      ...row,
      url: workspaceUrl(ctx, ideaPath(ideaRow.num, `evidence-${row.id}`)),
    };
  },
});

const evidenceUpdate = defineOp({
  name: "evidence.update",
  summary: "Edit evidence. Agents can edit their own.",
  kind: "write",
  positional: ["id"],
  input: z.strictObject({
    id: recordId.describe("Evidence ID."),
    kind: z.enum(s.evidenceKind.enumValues).optional(),
    text: z.string().trim().min(1).max(1200).optional(),
    verdict: z.enum(s.evidenceVerdict.enumValues).optional(),
    strength: z.enum(s.evidenceStrength.enumValues).optional(),
    experiment: recordId.nullable().optional(),
    assumption: recordId.nullable().optional(),
    value: z
      .string()
      .trim()
      .max(120)
      .nullable()
      .optional()
      .describe("Optional numeric metric or monetary figure (e.g. '6,8 %')."),
    link: z
      .string()
      .trim()
      .max(500)
      .nullable()
      .optional()
      .describe("Optional source URL or reference."),
    occurredOn: date.optional(),
    sourceLabel: z.string().trim().max(200).nullable().optional(),
  }),
  async handler(ctx, { id, experiment, assumption, ...fields }) {
    const [row] = await ctx.db
      .select()
      .from(s.evidence)
      .where(eq(s.evidence.id, id));
    const existing = found(row, "Evidence");
    if (ctx.actor.kind === "agent" && existing.creatorId !== ctx.actor.id)
      forbidden("Agents cannot overwrite human-recorded evidence.");
    const updates: Partial<typeof s.evidence.$inferInsert> = {
      ...fields,
      updatedAt: stamp(ctx),
    };
    if (experiment !== undefined) updates.experimentId = experiment;
    if (assumption !== undefined) updates.assumptionId = assumption;
    return ctx.audit.update("evidence", existing, updates);
  },
});

const evidenceRemove = defineOp({
  name: "evidence.remove",
  summary: "Remove evidence. Agents can remove their own.",
  kind: "destructive",
  positional: ["id"],
  input: z.strictObject({ id: recordId.describe("Evidence ID."), dryRun }),
  async handler(ctx, { id, dryRun }) {
    const [row] = await ctx.db
      .select()
      .from(s.evidence)
      .where(eq(s.evidence.id, id));
    const existing = found(row, "Evidence");
    if (ctx.actor.kind === "agent" && existing.creatorId !== ctx.actor.id)
      forbidden("Agents may only remove evidence they recorded.");
    const plan = new Deletion(ctx, id, dryRun);
    plan.remove("evidence", [existing]);
    return { ...(await plan.finish("Removed evidence.")), removed: !dryRun };
  },
});

const evidenceList = defineOp({
  name: "evidence.list",
  summary: "Filter evidence by idea or strength.",
  kind: "read",
  input: z.strictObject({
    idea: ideaRef.optional(),
    experiment: recordId.optional(),
    assumption: recordId.optional(),
    strength: z.enum(s.evidenceStrength.enumValues).optional(),
    verdict: z.enum(s.evidenceVerdict.enumValues).optional(),
    limit,
  }),
  async handler(
    ctx,
    { idea: ref, experiment, assumption, strength, verdict, limit },
  ) {
    const ideaRow = ref ? await getIdea(ctx, ref) : undefined;
    return ctx.db
      .select({
        id: s.evidence.id,
        ideaId: s.evidence.ideaId,
        ideaNum: s.idea.num,
        ideaTitle: s.idea.title,
        experimentId: s.evidence.experimentId,
        assumptionId: s.evidence.assumptionId,
        kind: s.evidence.kind,
        text: s.evidence.text,
        value: s.evidence.value,
        link: s.evidence.link,
        fileId: s.evidence.fileId,
        occurredOn: s.evidence.occurredOn,
        sourceLabel: s.evidence.sourceLabel,
        verdict: s.evidence.verdict,
        strength: s.evidence.strength,
        creator: creatorActor.handle,
        creatorKind: creatorActor.kind,
        createdAt: s.evidence.createdAt,
      })
      .from(s.evidence)
      .innerJoin(s.idea, eq(s.idea.id, s.evidence.ideaId))
      .innerJoin(creatorActor, eq(creatorActor.id, s.evidence.creatorId))
      .where(
        and(
          ideaRow ? eq(s.evidence.ideaId, ideaRow.id) : undefined,
          experiment ? eq(s.evidence.experimentId, experiment) : undefined,
          assumption ? eq(s.evidence.assumptionId, assumption) : undefined,
          strength ? eq(s.evidence.strength, strength) : undefined,
          verdict ? eq(s.evidence.verdict, verdict) : undefined,
        ),
      )
      .orderBy(desc(s.evidence.occurredOn), desc(s.evidence.createdAt))
      .limit(limit ?? 100);
  },
});

// ---- Playbooks (Vorlagen) ----

// A step becomes a task, so its text follows the task's rule (checkSteps).
const playbookStepSchema = z.strictObject({
  title: z.string().trim().min(1),
  body: z.string().trim().nullable().optional(),
  weight: z.enum(s.weight.enumValues),
  defaultAssignee: z.enum(["owner", "agent", "nobody"]),
  dayOffset: z.number().int().min(0).max(90),
});

function checkSteps(
  ctx: OpContext,
  steps: readonly { title: string; body?: string | null }[] = [],
) {
  for (const step of steps) {
    checkText(ctx, "title", step.title);
    checkText(ctx, "body", step.body);
  }
}

const playbookList = defineOp({
  name: "playbook.list",
  mcp: "code-only",
  summary: "List built-in and custom playbooks.",
  kind: "read",
  input: z.strictObject({
    archived: z.boolean().optional().describe("Include archived playbooks."),
    limit,
  }),
  async handler(ctx, { archived, limit }) {
    const rows = await ctx.db
      .select()
      .from(s.playbook)
      .where(archived ? undefined : isNull(s.playbook.archivedAt))
      .orderBy(desc(s.playbook.builtIn), asc(s.playbook.name))
      .limit(limit ?? 100);
    // Keep built-in playbooks in their natural methodical order.
    const builtInOrder = new Map(builtInPlaybooks.map((p, i) => [p.slug, i]));
    return rows.sort((a, b) => {
      const idxA = builtInOrder.get(a.slug);
      const idxB = builtInOrder.get(b.slug);
      if (idxA !== undefined && idxB !== undefined) return idxA - idxB;
      if (idxA !== undefined) return -1;
      if (idxB !== undefined) return 1;
      return a.name.localeCompare(b.name, "de");
    });
  },
});

const playbookGet = defineOp({
  name: "playbook.get",
  mcp: "code-only",
  summary: "Read test criteria and task templates.",
  kind: "read",
  positional: ["slug"],
  input: z.strictObject({ slug }),
  async handler(ctx, { slug }) {
    const row = await getPlaybook(ctx, slug);
    return { ...row, url: workspaceUrl(ctx, playbookPath(row.slug)) };
  },
});

const playbookCreate = defineOp({
  name: "playbook.create",
  mcp: "code-only",
  summary: "Create a custom playbook (human only).",
  kind: "write",
  positional: ["slug", "name"],
  input: z.strictObject({
    slug,
    name: z
      .string()
      .trim()
      .min(1)
      .max(120)
      .describe("Human-readable playbook name."),
    whenToUse: z
      .string()
      .trim()
      .min(1)
      .max(600)
      .describe("When to pick this playbook."),
    hypothesisTemplate: z
      .string()
      .trim()
      .min(1)
      .max(600)
      .describe("Default hypothesis template."),
    metric: z
      .string()
      .trim()
      .min(1)
      .max(300)
      .describe("Primary metric measured by this playbook."),
    defaultThreshold: z
      .string()
      .trim()
      .min(1)
      .max(300)
      .describe("Default success threshold."),
    typicalDurationDays: z
      .number()
      .int()
      .min(1)
      .max(180)
      .describe("Typical experiment duration in days."),
    durationLabel: z
      .string()
      .trim()
      .min(1)
      .max(60)
      .optional()
      .describe("Short duration display label (e.g. '1–2 Wochen')."),
    steps: oneOrMany(playbookStepSchema, 20)
      .optional()
      .describe("Ordered task templates spawned on experiment start."),
    notice: z
      .string()
      .trim()
      .max(1200)
      .nullable()
      .optional()
      .describe("Optional legal or methodological notice (e.g. UWG § 7)."),
  }),
  async handler(ctx, input) {
    human(ctx);
    checkSteps(ctx, input.steps);
    const wsLanguage = await resolvedWorkspaceLanguage(ctx.db);
    const row = await ctx.audit.insert("playbook", {
      slug: input.slug,
      name: input.name,
      whenToUse: input.whenToUse,
      hypothesisTemplate: input.hypothesisTemplate,
      metric: input.metric,
      defaultThreshold: input.defaultThreshold,
      typicalDurationDays: input.typicalDurationDays,
      durationLabel:
        input.durationLabel ??
        t(wsLanguage, "serverPlaybooks.defaultDurationDays", {
          days: input.typicalDurationDays,
        }),
      steps: input.steps ?? [],
      notice: input.notice ?? null,
      builtIn: false,
      creatorId: ctx.actor.id,
      updatedAt: stamp(ctx),
    });
    return { ...row, url: workspaceUrl(ctx, playbookPath(row.slug)) };
  },
});

const playbookUpdate = defineOp({
  name: "playbook.update",
  mcp: "code-only",
  summary: "Edit a playbook (human only).",
  kind: "write",
  positional: ["slug"],
  input: z.strictObject({
    slug,
    name: z.string().trim().min(1).max(120).optional(),
    whenToUse: z.string().trim().min(1).max(600).optional(),
    hypothesisTemplate: z.string().trim().min(1).max(600).optional(),
    metric: z.string().trim().min(1).max(300).optional(),
    defaultThreshold: z.string().trim().min(1).max(300).optional(),
    typicalDurationDays: z.number().int().min(1).max(180).optional(),
    durationLabel: z.string().trim().min(1).max(60).optional(),
    steps: oneOrMany(playbookStepSchema, 20).optional(),
    notice: z.string().trim().max(1200).nullable().optional(),
  }),
  async handler(ctx, { slug: targetSlug, ...fields }) {
    human(ctx);
    checkSteps(ctx, fields.steps);
    const existing = await getPlaybook(ctx, targetSlug);
    return ctx.audit.update("playbook", existing, {
      ...fields,
      updatedAt: stamp(ctx),
    });
  },
});

const playbookCopy = defineOp({
  name: "playbook.copy",
  mcp: "code-only",
  summary: "Copy to a new slug (human only).",
  kind: "write",
  positional: ["slug", "newSlug"],
  input: z.strictObject({
    slug,
    newSlug: slug.describe("Slug for the copied playbook."),
    name: z.string().trim().min(1).max(120).optional(),
  }),
  async handler(ctx, { slug: sourceSlug, newSlug, name }) {
    human(ctx);
    const source = await getPlaybook(ctx, sourceSlug);
    const wsLanguage = await resolvedWorkspaceLanguage(ctx.db);
    const resolved = resolvePlaybookForLanguage(source, wsLanguage);
    const row = await ctx.audit.insert("playbook", {
      slug: newSlug,
      name:
        name ??
        t(wsLanguage, "serverPlaybooks.copyName", { name: resolved.name }),
      whenToUse: resolved.whenToUse,
      hypothesisTemplate: resolved.hypothesisTemplate,
      metric: resolved.metric,
      defaultThreshold: resolved.defaultThreshold,
      typicalDurationDays: resolved.typicalDurationDays,
      durationLabel: resolved.durationLabel,
      steps: resolved.steps,
      notice: resolved.notice,
      builtIn: false,
      creatorId: ctx.actor.id,
      updatedAt: stamp(ctx),
    });
    return { ...row, url: workspaceUrl(ctx, playbookPath(row.slug)) };
  },
});

const playbookArchive = defineOp({
  name: "playbook.archive",
  mcp: "code-only",
  summary: "Archive a playbook (human only).",
  kind: "destructive",
  positional: ["slug"],
  input: z.strictObject({ slug }),
  async handler(ctx, { slug: targetSlug }) {
    human(ctx);
    const existing = await getPlaybook(ctx, targetSlug);
    if (existing.archivedAt) return existing;
    return ctx.audit.update("playbook", existing, {
      archivedAt: stamp(ctx),
      updatedAt: stamp(ctx),
    });
  },
});

// ---- Sweep hook for Ideenbörse Inbox cards ----

export async function sweepIdeas(ctx: RunContext) {
  const todayDate = today(ctx);
  let experimentDueNotified = 0;
  let ideaRevisitNotified = 0;

  // 1. Due running experiments -> "Experiment auswerten"
  const dueExperiments = await ctx.db
    .select({
      experiment: s.experiment,
      idea: s.idea,
    })
    .from(s.experiment)
    .innerJoin(s.idea, eq(s.idea.id, s.experiment.ideaId))
    .where(
      and(
        eq(s.experiment.state, "laeuft"),
        lte(s.experiment.dueOn, todayDate),
        isNull(s.idea.archivedAt),
      ),
    );
  for (const { experiment: exp, idea: ideaRow } of dueExperiments) {
    const [latest] = await ctx.db
      .select({
        id: s.inboxItem.id,
        clearedAt: s.inboxItem.clearedAt,
        action: s.inboxItem.action,
      })
      .from(s.inboxItem)
      .where(
        and(
          eq(s.inboxItem.experimentId, exp.id),
          eq(s.inboxItem.kind, "experiment_due"),
        ),
      )
      .orderBy(desc(s.inboxItem.createdAt))
      .limit(1);
    if (
      !latest ||
      (latest.clearedAt !== null && latest.action === "rescheduled")
    ) {
      const recipient = exp.ownerId ?? ideaRow.ownerId ?? ideaRow.creatorId;
      await notifyIdeaInbox(ctx, {
        kind: "experiment_due",
        actorId: recipient,
        ideaId: ideaRow.id,
        ideaNum: ideaRow.num,
        ideaTitle: ideaRow.title,
        experimentId: exp.id,
      });
      await ctx.audit.flush(
        `Notified about due experiment for I-${ideaRow.num}.`,
      );
      experimentDueNotified++;
    }
  }

  // 2. Parked ideas whose revisit date arrived -> "Wieder ansehen?"
  const revisitIdeas = await ctx.db
    .select()
    .from(s.idea)
    .where(
      and(
        eq(s.idea.stage, "geparkt"),
        isNull(s.idea.archivedAt),
        lte(s.idea.revisitOn, todayDate),
      ),
    );
  for (const ideaRow of revisitIdeas) {
    const [latest] = await ctx.db
      .select({
        id: s.inboxItem.id,
        clearedAt: s.inboxItem.clearedAt,
        action: s.inboxItem.action,
      })
      .from(s.inboxItem)
      .where(
        and(
          eq(s.inboxItem.ideaId, ideaRow.id),
          eq(s.inboxItem.kind, "idea_revisit"),
        ),
      )
      .orderBy(desc(s.inboxItem.createdAt))
      .limit(1);
    if (
      !latest ||
      (latest.clearedAt !== null && latest.action === "rescheduled")
    ) {
      const recipient = ideaRow.ownerId ?? ideaRow.creatorId;
      await notifyIdeaInbox(ctx, {
        kind: "idea_revisit",
        actorId: recipient,
        ideaId: ideaRow.id,
        ideaNum: ideaRow.num,
        ideaTitle: ideaRow.title,
      });
      await ctx.audit.flush(
        `Notified to revisit parked idea I-${ideaRow.num}.`,
      );
      ideaRevisitNotified++;
    }
  }

  return { experimentDueNotified, ideaRevisitNotified };
}

export const ideaOps = [
  ideaCreate,
  ideaUpdate,
  ideaGet,
  ideaList,
  ideaStageOp,
  ideaDecide,
  ideaReopen,
  ideaArchive,
  ideaApprove,
  ideaReject,
  ideaVoteOp,
  ideaUnvoteOp,
  ideaRateOp,
  ideaPromote,
  ideaCommentAdd,
  resolveIdeaSuggestion("idea.suggestion.apply", true),
  resolveIdeaSuggestion("idea.suggestion.dismiss", false),
  roundStart,
  roundVote,
  roundClose,
  roundStatus,
  assumptionAdd,
  assumptionUpdate,
  assumptionRemove,
  experimentCreate,
  experimentUpdate,
  experimentStart,
  experimentConclude,
  experimentList,
  evidenceAdd,
  evidenceUpdate,
  evidenceRemove,
  evidenceList,
  playbookList,
  playbookGet,
  playbookCreate,
  playbookUpdate,
  playbookCopy,
  playbookArchive,
] as const;
